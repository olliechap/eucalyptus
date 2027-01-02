//! Cook, cache, hot reload and release tests over a scratch project.

// Hot reload polls with the wall clock, as the editor does; nothing here runs on a tick.
#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
#[cfg(mesh)]
use std::time::Duration;
#[cfg(import)]
use std::time::Instant;

use euc_asset_db::{types, AssetDb, AssetId, DbSettings};
#[cfg(mesh)]
use euc_asset_db::{ContentHash, Origin, ProvenanceEntry, UserId};
#[cfg(mesh)]
use euc_io::package::VerifyMode;
#[cfg(mesh)]
use euc_io::{PackageMount, Vfs};

#[cfg(any(mesh, opus_encode))]
use crate::cook::decode_audio;
use crate::cook::{CookMode, CookTarget, Cooker};
use crate::decode_wav;
#[cfg(import)]
use crate::encode_png;
#[cfg(import)]
use crate::hot_reload::{ChangeKind, HotReload};
use crate::texture::CookedTexture;
#[cfg(mesh)]
use crate::{decode_cooked_mesh, AssetError, CompressedClip};
use crate::{PipelineSettings, TextureFormat};

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-cook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content")).unwrap();
        Self(dir)
    }
    fn content(&self) -> PathBuf {
        self.0.join("content")
    }
    fn write(&self, path: &str, bytes: &[u8]) {
        let full = self.content().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }
    fn cooker(&self) -> Cooker {
        let settings = PipelineSettings {
            local_parallelism: 2,
            hot_reload_debounce_ms: 0,
            ddc_local_max_gb: 1,
            ..PipelineSettings::default()
        };
        Cooker::with_settings(&self.0, &self.content(), settings).unwrap()
    }
    fn db(&self) -> AssetDb {
        AssetDb::open(&self.content(), DbSettings::default()).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(mesh)]
fn wav(sample: i16) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend(38u32.to_le_bytes());
    b.extend(b"WAVE");
    b.extend(b"fmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend(96000u32.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(4u32.to_le_bytes());
    b.extend(sample.to_le_bytes());
    b.extend((-sample).to_le_bytes());
    b
}

/// A triangle glTF whose positions live in `tri.bin`.
#[cfg(mesh)]
fn tri_gltf() -> &'static str {
    r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"tri.bin","byteLength":36}],
"bufferViews":[{"buffer":0,"byteLength":36}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
"meshes":[{"name":"tri","primitives":[{"attributes":{"POSITION":0}}]}],
"nodes":[{"name":"tri","mesh":0}]}"#
}

#[cfg(mesh)]
fn tri_bin(scale: f32) -> Vec<u8> {
    [0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, scale, 0.0]
        .iter()
        .flat_map(|v: &f32| v.to_le_bytes())
        .collect()
}

#[cfg(mesh)]
fn fill(project: &Project) {
    project.write("chars/rig.glb", &crate::gltf_import::tests::skinned_glb());
    project.write("props/tri.gltf", tri_gltf().as_bytes());
    project.write("props/tri.bin", &tri_bin(1.0));
    let png = encode_png(4, 4, &[200u8; 64]).unwrap();
    project.write("textures/wall.png", &png);
    project.write("textures/wall_n.png", &png);
    project.write("sounds/blip.wav", &wav(1000));
    project.write("data/tuning.ron", b"(speed: 3)");
}

fn artifact<'a>(report: &'a crate::CookReport, path: &str) -> &'a crate::Artifact {
    let source = report.sources.iter().find(|s| s.path == path).unwrap();
    source.artifacts.iter().find(|a| a.id == source.id).unwrap()
}

#[cfg(mesh)]
#[test]
fn development_cooks_every_type_and_the_second_cook_hits_the_cache() {
    let project = Project::new("dev");
    fill(&project);
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cooker
        .cook(&mut db, &CookTarget::editor(), CookMode::Development, None)
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    assert_eq!(report.sources.len(), 6);
    assert_eq!(report.ddc.hits, 0);

    // The skinned scene gives sub-assets of every kind.
    let rig = report
        .sources
        .iter()
        .find(|s| s.path == "chars/rig.glb")
        .unwrap();
    let kinds: Vec<&str> = rig.artifacts.iter().map(|a| a.type_id.as_str()).collect();
    for kind in [
        types::TEXTURE,
        types::MATERIAL,
        types::MESH,
        types::SKELETON,
        types::ANIMATION,
        types::SCENE,
    ] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    let mesh = rig
        .artifacts
        .iter()
        .find(|a| a.type_id == types::MESH)
        .unwrap();
    assert_eq!(mesh.sub_path.as_deref(), Some("mesh/body"));
    assert_eq!(db.get(mesh.id).unwrap().parent, Some(rig.id));
    assert_eq!(decode_cooked_mesh(&mesh.bytes).unwrap().triangle_count(), 1);
    let clip = rig
        .artifacts
        .iter()
        .find(|a| a.type_id == types::ANIMATION)
        .unwrap();
    assert_eq!(CompressedClip::decode(&clip.bytes).unwrap().tracks.len(), 2);

    // Editor textures are uncompressed; the normal map is linear.
    let wall = CookedTexture::decode(&artifact(&report, "textures/wall.png").bytes).unwrap();
    assert_eq!(wall.format, TextureFormat::Rgba8Srgb);
    let normal = CookedTexture::decode(&artifact(&report, "textures/wall_n.png").bytes).unwrap();
    assert_eq!(normal.format, TextureFormat::Rgba8);
    let audio = decode_audio(&artifact(&report, "sounds/blip.wav").bytes).unwrap();
    assert_eq!(audio.samples.len(), 2);

    // The glTF's buffer is a build dependency of the scene.
    let tri = db.by_path("props/tri.gltf").unwrap();
    let bin = db.by_path("props/tri.bin").unwrap();
    assert_eq!(db.get(bin).unwrap().type_id, types::FILE);
    assert!(db
        .graph()
        .dependents(bin, euc_asset_db::EdgeMask::ALL)
        .contains(&tri));

    // A second cook, even with a fresh database, comes from the cache.
    let mut again = project.db();
    let second = cooker
        .cook(
            &mut again,
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert_eq!(second.ddc.misses, 0, "{:?}", second.ddc);
    assert!(second.ddc.hits > 0);
    assert!(second.artifacts().all(|a| a.cache_hit));
    let first: Vec<_> = report.artifacts().map(|a| (a.id, a.hash)).collect();
    let next: Vec<_> = second.artifacts().map(|a| (a.id, a.hash)).collect();
    assert_eq!(first, next, "same ids and bytes");

    // Another target misses, and compresses its textures.
    let client = cooker
        .cook(
            &mut again,
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert!(client.ddc.misses > 0);
    let wall = CookedTexture::decode(&artifact(&client, "textures/wall.png").bytes).unwrap();
    assert_eq!(wall.format, TextureFormat::Bc7Srgb);
    let normal = CookedTexture::decode(&artifact(&client, "textures/wall_n.png").bytes).unwrap();
    assert_eq!(normal.format, TextureFormat::Bc5);
}

#[cfg(mesh)]
#[test]
fn hot_reload_recooks_each_type_and_dependents() {
    let project = Project::new("hot");
    fill(&project);
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let vfs = Vfs::new();
    let mut hot = HotReload::new(&cooker, target.clone());
    assert!(hot
        .poll(&cooker, &mut db, Some(&vfs), Instant::now())
        .unwrap()
        .is_empty());

    let png = encode_png(2, 2, &[10u8; 16]).unwrap();
    let edits: Vec<(&str, Vec<u8>)> = vec![
        ("textures/wall.png", png),
        ("sounds/blip.wav", wav(-2000)),
        ("data/tuning.ron", b"(speed: 4)".to_vec()),
    ];
    for (path, bytes) in &edits {
        let id = db.by_path(path).unwrap();
        let before = db.get(id).unwrap().cooked[0].hash;
        project.write(path, bytes);
        let changes = hot
            .poll(&cooker, &mut db, Some(&vfs), Instant::now())
            .unwrap();
        assert_eq!(changes.len(), 1, "{path}: {changes:?}");
        let change = &changes[0];
        assert_eq!(change.kind, ChangeKind::Modified);
        assert_eq!(change.asset, Some(id));
        assert_eq!(change.recooked, [id], "{path}");
        assert!(change.errors.is_empty(), "{:?}", change.errors);
        assert_ne!(
            db.get(id).unwrap().cooked[0].hash,
            before,
            "{path} re-cooked"
        );
    }

    // A scene re-imports when its bytes change.
    let rig = db.by_path("chars/rig.glb").unwrap();
    let mesh = db
        .children(rig)
        .into_iter()
        .find(|c| db.get(*c).unwrap().type_id == types::MESH)
        .unwrap();
    let before = db.get(mesh).unwrap().cooked[0].hash;
    let mut doc = crate::gltf_import::tests::skinned_glb();
    let at = doc
        .windows(12)
        .position(|w| w == [0, 0, 128, 63, 0, 0, 0, 0, 0, 0, 0, 0].as_slice())
        .unwrap();
    doc[at + 2..at + 4].copy_from_slice(&[0, 64]); // x of the second position: 1.0 -> 2.0
    project.write("chars/rig.glb", &doc);
    let changes = hot
        .poll(&cooker, &mut db, Some(&vfs), Instant::now())
        .unwrap();
    assert_eq!(changes[0].recooked, [rig]);
    assert!(changes[0].artifacts.contains(&mesh));
    assert_ne!(db.get(mesh).unwrap().cooked[0].hash, before);

    // Editing a glTF's buffer re-cooks the glTF that reads it.
    let tri = db.by_path("props/tri.gltf").unwrap();
    let bin = db.by_path("props/tri.bin").unwrap();
    let tri_mesh = AssetId::derive(tri, "mesh/tri");
    let mesh_before = db.get(tri_mesh).unwrap().cooked[0].hash;
    project.write("props/tri.bin", &tri_bin(2.0));
    let changes = hot
        .poll(&cooker, &mut db, Some(&vfs), Instant::now())
        .unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].asset, Some(bin));
    assert!(changes[0].dependents.contains(&tri));
    assert_eq!(changes[0].recooked, [tri]);
    assert_ne!(db.get(tri_mesh).unwrap().cooked[0].hash, mesh_before);
}

#[cfg(mesh)]
#[test]
fn the_watcher_waits_for_the_debounce() {
    let project = Project::new("debounce");
    project.write("data/a.ron", b"(a: 1)");
    let mut watch =
        crate::hot_reload::ContentWatch::new(&project.content(), Duration::from_millis(100));
    let t0 = Instant::now();
    project.write("data/a.ron", b"(a: 22)");
    assert!(watch.poll(t0).is_empty(), "too soon");
    assert!(watch.poll(t0 + Duration::from_millis(50)).is_empty());
    let ready = watch.poll(t0 + Duration::from_millis(150));
    assert_eq!(ready, [("data/a.ron".to_string(), ChangeKind::Modified)]);
    project.write("data/b.ron", b"(b: 1)");
    std::fs::remove_file(project.content().join("data/a.ron")).unwrap();
    let later = t0 + Duration::from_secs(1);
    assert!(watch.poll(later).is_empty());
    let ready = watch.poll(later + Duration::from_millis(100));
    assert_eq!(
        ready,
        [
            ("data/a.ron".to_string(), ChangeKind::Removed),
            ("data/b.ron".to_string(), ChangeKind::Added)
        ]
    );
}

/// ADB-12: a poll of more changes than `assetdb.watch_storm_paths` goes to the database as one
/// refresh, sidecars included, so ids a switched branch brings are the ones it has.
#[cfg(mesh)]
#[test]
fn a_storm_goes_to_one_refresh() {
    let project = Project::new("storm");
    fill(&project);
    for i in 0..4 {
        project.write(&format!("data/s{i}.ron"), format!("(n: {i})").as_bytes());
    }
    let cooker = project.cooker();
    let settings = DbSettings {
        watch_storm_paths: 5,
        ..DbSettings::default()
    };
    let mut db = AssetDb::open(&project.content(), settings).unwrap();
    let target = CookTarget::editor();
    cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let t0 = Instant::now();
    let debounce = Duration::from_millis(100);
    let mut watch = crate::hot_reload::ContentWatch::new(&project.content(), debounce);
    let mut hot = HotReload::new(&cooker, target);
    let meta = |rel: &str| project.content().join(format!("{rel}.meta"));

    // Five changes are not a storm: each is the caller's, and only the sidecar is read.
    let mut retagged = euc_asset_db::MetaFile::read(&meta("data/s0.ron")).unwrap();
    retagged.tags = vec!["branch".into()];
    retagged.write(&meta("data/s0.ron")).unwrap();
    for i in 0..4 {
        project.write(&format!("data/s{i}.ron"), format!("(n: 1{i})").as_bytes());
    }
    assert!(watch.poll_db(&mut db, t0).changes.is_empty());
    let few = watch.poll_db(&mut db, t0 + debounce);
    assert_eq!(few.changes.len(), 4, "{few:?}");
    let stats = few.refresh.expect("the sidecar edit");
    assert_eq!((stats.changed, stats.sidecars_read), (1, 1), "{stats:?}");
    let s0 = db.by_path("data/s0.ron").unwrap();
    assert_eq!(db.get(s0).unwrap().tags, ["branch"]);

    // A switch: a rename with its sidecar, a new file with the id its branch gave it, a
    // glTF's buffer gone, and an edit.
    let s1 = db.by_path("data/s1.ron").unwrap();
    let tri = db.by_path("props/tri.gltf").unwrap();
    let bin = db.by_path("props/tri.bin").unwrap();
    let content = project.content();
    std::fs::rename(content.join("data/s1.ron"), content.join("data/t1.ron")).unwrap();
    std::fs::rename(meta("data/s1.ron"), meta("data/t1.ron")).unwrap();
    let new_id = AssetId::new_v7();
    let mut theirs = euc_asset_db::MetaFile::read(&meta("data/s2.ron")).unwrap();
    theirs.id = new_id;
    project.write("data/new.ron", b"(n: 9)");
    theirs.write(&meta("data/new.ron")).unwrap();
    std::fs::remove_file(project.content().join("props/tri.bin")).unwrap();
    std::fs::remove_file(meta("props/tri.bin")).unwrap();
    project.write("data/s3.ron", b"(n: 33)");
    let t1 = t0 + Duration::from_secs(1);
    let first = watch.poll_db(&mut db, t1);
    assert!(first.changes.is_empty() && first.refresh.is_none());
    let storm = watch.poll_db(&mut db, t1 + debounce);
    let stats = storm.refresh.expect("a storm");
    assert_eq!((stats.added, stats.removed), (1, 1), "{stats:?}");
    assert_eq!(storm.changes.len(), 5, "{storm:?}");
    assert_eq!(storm.removed.get("props/tri.bin"), Some(&bin));
    assert_eq!(db.by_path("data/t1.ron"), Some(s1), "a rename keeps its id");
    assert_eq!(db.by_path("data/new.ron"), Some(new_id));
    assert!(db.get(bin).is_none());
    assert_eq!(db.get(s0).unwrap().tags, ["branch"]);
    let later = watch.poll_db(&mut db, t1 + debounce * 2);
    assert_eq!(later, Default::default(), "the storm is over");

    // Hot reload over the same switch, from a database that has not seen it: the glTF that
    // read the removed buffer is found, and no sidecar is written over.
    let settings = DbSettings {
        watch_storm_paths: 0,
        ..DbSettings::default()
    };
    drop(db);
    let mut db = AssetDb::open(&project.content(), settings).unwrap();
    db.set_edges(tri, &[(bin, euc_asset_db::EdgeKind::Build)]);
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert!(!changes.is_empty());
    assert_eq!(
        euc_asset_db::MetaFile::read(&meta("data/new.ron"))
            .unwrap()
            .id,
        new_id
    );
    let new = changes.iter().find(|c| c.path == "data/new.ron").unwrap();
    assert_eq!(new.recooked, [new_id], "{new:?}");
}

/// ADB-12: a few files that arrive with their own `.meta`, as a small pull brings, keep the ids
/// they came with, and a `.meta` that cannot be read is reported and left as it is.
#[cfg(mesh)]
#[test]
fn a_small_pull_keeps_the_ids_it_brings() {
    let project = Project::new("small-pull");
    fill(&project);
    project.write("data/s0.ron", b"(n: 0)");
    project.write("data/s1.ron", b"(n: 1)");
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let mut hot = HotReload::new(&cooker, target);
    let content = project.content();
    let meta = |rel: &str| content.join(format!("{rel}.meta"));
    let read = |rel: &str| euc_asset_db::MetaFile::read(&meta(rel)).unwrap();

    // A new file with its branch's id, and a glTF's buffer renamed with its sidecar.
    let new_id = AssetId::new_v7();
    let mut theirs = read("data/s0.ron");
    theirs.id = new_id;
    project.write("data/new.ron", b"(n: 9)");
    theirs.write(&meta("data/new.ron")).unwrap();
    let tri = db.by_path("props/tri.gltf").unwrap();
    let bin = db.by_path("props/tri.bin").unwrap();
    let old = content.join("props/tri.bin");
    std::fs::rename(&old, content.join("props/tri2.bin")).unwrap();
    std::fs::rename(meta("props/tri.bin"), meta("props/tri2.bin")).unwrap();
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 3, "{changes:?}");
    assert_eq!(db.by_path("data/new.ron"), Some(new_id));
    assert_eq!(read("data/new.ron").id, new_id);
    assert_eq!(db.by_path("props/tri2.bin"), Some(bin));
    assert_eq!(read("props/tri2.bin").id, bin);
    let removed = changes.iter().find(|c| c.path == "props/tri.bin").unwrap();
    assert_eq!(removed.kind, ChangeKind::Removed);
    assert_eq!(removed.asset, Some(bin));
    assert!(removed.dependents.contains(&tri), "{removed:?}");

    // A conflicted sidecar beside a new file: an error for that file alone, its bytes kept.
    let conflict = b"<<<<<<< ours\n(id: 1)\n=======\n(id: 2)\n>>>>>>> theirs\n";
    project.write("data/bad.ron", b"(n: 7)");
    std::fs::write(meta("data/bad.ron"), conflict).unwrap();
    project.write("data/s1.ron", b"(n: 11)");
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert_eq!(
        (changes[0].path.as_str(), changes[0].asset),
        ("data/bad.ron", None)
    );
    assert_eq!(changes[0].errors.len(), 1, "{changes:?}");
    assert!(changes[1].errors.is_empty() && !changes[1].recooked.is_empty());
    assert_eq!(std::fs::read(meta("data/bad.ron")).unwrap(), conflict);

    // A storm that brings a conflicted sidecar to a file with a record drops the record, and
    // does not write over the sidecar either.
    drop(db);
    let settings = DbSettings {
        watch_storm_paths: 0,
        ..DbSettings::default()
    };
    let mut db = AssetDb::open(&content, settings).unwrap();
    project.write("data/s0.ron", b"(n: 100)");
    std::fs::write(meta("data/s0.ron"), conflict).unwrap();
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].errors.len(), 1, "{changes:?}");
    assert_eq!(std::fs::read(meta("data/s0.ron")).unwrap(), conflict);
}

/// ADB-16: a sidecar edit reaches the database in a small poll, the database's own writes do
/// not go round again, and a sidecar that stops parsing is reported and left as it is.
#[cfg(mesh)]
#[test]
fn a_small_sidecar_edit_reaches_the_database() {
    let project = Project::new("sidecar-edit");
    project.write("data/a.ron", b"(n: 0)");
    project.write("data/b.ron", b"(n: 1)");
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let content = project.content();
    let meta = |rel: &str| content.join(format!("{rel}.meta"));
    let a = db.by_path("data/a.ron").unwrap();
    let mut watch = crate::hot_reload::ContentWatch::new(&content, Duration::ZERO);
    let mut hot = HotReload::new(&cooker, target);

    // Edited by hand: no source changed, and the record says what the file says.
    let mut edited = euc_asset_db::MetaFile::read(&meta("data/a.ron")).unwrap();
    edited.tags = vec!["crate".into()];
    edited.write(&meta("data/a.ron")).unwrap();
    let polled = watch.poll_db(&mut db, Instant::now());
    assert!(
        polled.changes.is_empty() && polled.unread.is_empty(),
        "{polled:?}"
    );
    assert_eq!(polled.refresh.map(|stats| stats.changed), Some(1));
    assert_eq!(db.get(a).unwrap().tags, ["crate"]);
    assert_eq!(
        db.get(a).unwrap().cooked.len(),
        1,
        "what the cook made stays"
    );
    // Written by the database: the poll sees the file change and finds nothing new in it.
    let mut txn = db.write();
    txn.set_tags(a, &["barrel".to_string()]);
    txn.commit().unwrap();
    assert_eq!(
        watch.poll_db(&mut db, Instant::now()),
        crate::hot_reload::WatchPoll::default()
    );

    // A conflict in the sidecar alone. Hot reload names it, and a cook afterwards too.
    let conflict = b"<<<<<<< ours\n(id: 1)\n=======\n(id: 2)\n>>>>>>> theirs\n";
    std::fs::write(meta("data/a.ron"), conflict).unwrap();
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].path, "data/a.ron.meta");
    assert!(changes[0].errors[0].starts_with("data/a.ron.meta"));
    assert_eq!(db.by_path("data/a.ron"), None);
    assert!(hot
        .poll(&cooker, &mut db, None, Instant::now())
        .unwrap()
        .is_empty());
    // The conflict settled: the asset is back under its id.
    edited.write(&meta("data/a.ron")).unwrap();
    assert!(hot
        .poll(&cooker, &mut db, None, Instant::now())
        .unwrap()
        .is_empty());
    assert_eq!(db.by_path("data/a.ron"), Some(a));
}

/// ADB-18: a poll that fails keeps the reimports it was asked for, and the next has them.
#[cfg(import)]
#[test]
fn a_failed_poll_keeps_the_reimports_it_did_not_finish() {
    let project = Project::new("sidecar-import-fails");
    let png = encode_png(4, 4, &[200u8; 64]).unwrap();
    project.write("maps/a.png", &png);
    project.write("maps/b.png", &png);
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let mut hot = HotReload::new(&cooker, target);
    let ids = ["maps/a.png", "maps/b.png"].map(|path| db.by_path(path).unwrap());
    for path in ["maps/a.png.meta", "maps/b.png.meta"] {
        let meta = project.content().join(path);
        let mut edited = euc_asset_db::MetaFile::read(&meta).unwrap();
        let settings = &mut edited.importer.settings;
        settings.insert("usage".into(), text("data"));
        edited.write(&meta).unwrap();
    }
    // A cooker that can cook nothing: there is no farm.
    let farm = PipelineSettings {
        hot_reload_debounce_ms: 0,
        execution: crate::CookExecution::Farm,
        ..PipelineSettings::default()
    };
    let broken = Cooker::with_settings(&project.0, &project.content(), farm).unwrap();
    for _ in 0..2 {
        assert!(hot.poll(&broken, &mut db, None, Instant::now()).is_err());
    }
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    let assets: Vec<_> = changes.iter().filter_map(|change| change.asset).collect();
    assert_eq!(assets, ids);
    assert!(changes.iter().all(|change| change.errors.is_empty()));
    assert_eq!(
        hot.poll(&cooker, &mut db, None, Instant::now()).unwrap(),
        []
    );
}

/// ADB-17: a sidecar edit that changes how a source is imported cooks it again, also when a
/// write took the edit in before the poll; other edits and the database's own writes do not. A
/// cook in the same process uses the edited settings too.
#[cfg(import)]
#[test]
fn a_sidecar_edit_of_import_settings_cooks_the_source_again() {
    let project = Project::new("sidecar-import");
    let png = encode_png(4, 4, &[200u8; 64]).unwrap();
    project.write("maps/a.png", &png);
    project.write("maps/b.png", &png);
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let mut hot = HotReload::new(&cooker, target);
    let meta = project.content().join("maps/a.png.meta");
    let edit = |change: &dyn Fn(&mut euc_asset_db::MetaFile)| {
        let mut edited = euc_asset_db::MetaFile::read(&meta).unwrap();
        change(&mut edited);
        edited.write(&meta).unwrap();
    };
    let set_usage = |usage: &'static str| {
        edit(&|meta| {
            meta.importer.settings.insert("usage".into(), text(usage));
        });
    };
    let a = db.by_path("maps/a.png").unwrap();
    let hash = |db: &AssetDb| db.get(a).unwrap().cooked[0];
    let tag = |db: &mut AssetDb, tag: &str| {
        let mut txn = db.write();
        txn.set_tags(a, &[tag.to_string()]);
        txn.commit().unwrap();
    };

    let first = hash(&db);
    set_usage("data");
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].path, "maps/a.png.meta");
    assert_eq!(
        (changes[0].asset, changes[0].kind),
        (Some(a), ChangeKind::Modified)
    );
    assert_eq!(changes[0].recooked, [a]);
    assert!(changes[0].errors.is_empty(), "{changes:?}");
    let second = hash(&db);
    assert_ne!(first, second);

    // Neither of these changes the import.
    tag(&mut db, "ours");
    assert_eq!(
        hot.poll(&cooker, &mut db, None, Instant::now()).unwrap(),
        []
    );
    edit(&|meta| meta.tags = vec!["theirs".into()]);
    assert_eq!(
        hot.poll(&cooker, &mut db, None, Instant::now()).unwrap(),
        []
    );
    assert_eq!(db.get(a).unwrap().tags, ["theirs"]);

    // The write finds the edit before the watcher does, and keeps it.
    set_usage("linear");
    tag(&mut db, "ours");
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].recooked, [a]);
    // With the source changed too, it is one change and one cook.
    set_usage("data");
    project.write("maps/a.png", &encode_png(4, 4, &[90u8; 64]).unwrap());
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].path, "maps/a.png");

    // No watcher: the next cook reads the edit, and names a sidecar that stopped parsing.
    set_usage("pixel");
    let target = CookTarget::editor();
    let report = cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let cooked = CookedTexture::decode(&artifact(&report, "maps/a.png").bytes).unwrap();
    assert_eq!(cooked.usage, crate::TextureUsage::Pixel);
    std::fs::write(&meta, b"<<<<<<< ours").unwrap();
    let report = cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    assert_eq!(report.unread.len(), 1, "{:?}", report.unread);
    assert_eq!(std::fs::read(&meta).unwrap(), b"<<<<<<< ours");
}

/// ADB-16: a cook takes in the sidecars that arrived since its database opened, and names each
/// one it cannot read, whatever the file's format, without writing over it.
#[cfg(mesh)]
#[test]
fn a_cook_names_every_unread_sidecar_and_writes_over_none() {
    let project = Project::new("cook-unread");
    fill(&project);
    project.write("data/a.ron", b"(n: 0)");
    project.write("fonts/f.ttf", b"font");
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    let content = project.content();
    let meta = |rel: &str| content.join(format!("{rel}.meta"));

    // They arrive after the open: one with an id, and conflicts on a source, on a file no
    // importer reads, and on a buffer a glTF reads.
    let id = AssetId::new_v7();
    euc_asset_db::MetaFile::new(id, "euc.data", euc_asset_db::ImporterMeta::default())
        .write(&meta("data/a.ron"))
        .unwrap();
    project.write("data/b.ron", b"(n: 1)");
    let conflict = b"<<<<<<< ours\n(id: 1)\n=======\n(id: 2)\n>>>>>>> theirs\n";
    let bad = ["data/b.ron", "fonts/f.ttf", "props/tri.bin"];
    for path in bad {
        std::fs::write(meta(path), conflict).unwrap();
    }
    let report = cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    assert_eq!(db.by_path("data/a.ron"), Some(id));
    assert_eq!(report.unread.len(), bad.len(), "{:?}", report.unread);
    for (line, path) in report.unread.iter().zip(bad) {
        assert!(line.starts_with(&format!("{path}.meta ")), "{line}");
        assert!(report.lines().contains(&format!("error {line}")));
        assert_eq!(std::fs::read(meta(path)).unwrap(), conflict);
        assert_eq!(db.by_path(path), None);
    }
    assert_eq!(report.errors(), report.unread, "the rest cooked");
    let tri = report
        .sources
        .iter()
        .find(|source| source.path == "props/tri.gltf")
        .unwrap();
    assert!(!tri.artifacts.is_empty());
    assert!(
        tri.warnings
            .iter()
            .any(|w| w.contains("props/tri.bin.meta")),
        "{:?}",
        tri.warnings
    );
    // A packaged cook refuses, and the determinism job names them as well.
    match cooker.cook(&mut db, &target, CookMode::Playtest, None) {
        Err(crate::AssetError::Blocked(lines)) => assert_eq!(lines, report.unread),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        cooker.double_cook(&mut db, &target).unwrap().errors,
        report.unread
    );
}

/// A file system stamps writes with a coarse time, so a rewrite of the same size soon after a
/// scan can keep the modified time the scan saw. The watcher still sees the new bytes.
#[cfg(mesh)]
#[test]
fn the_watcher_sees_a_rewrite_that_keeps_size_and_time() {
    let project = Project::new("racy");
    let path = project.content().join("data/a.ron");
    // One modified time for both writes, ahead of any scan, as a coarse clock would give.
    let stamp = std::time::SystemTime::now() + Duration::from_secs(24 * 3600);
    let write = |bytes: &[u8]| {
        project.write("data/a.ron", bytes);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(stamp).unwrap();
    };
    write(b"(a: 1)");
    let mut watch = crate::hot_reload::ContentWatch::new(&project.content(), Duration::ZERO);
    let t0 = Instant::now();
    assert!(watch.poll(t0).is_empty());
    write(b"(a: 2)");
    assert_eq!(
        watch.poll(t0),
        [("data/a.ron".to_string(), ChangeKind::Modified)]
    );
    assert!(watch.poll(t0).is_empty());
}

#[cfg(mesh)]
fn license_everything(db: &mut AssetDb, content: &Path) {
    let ids: Vec<(AssetId, String)> = db
        .records()
        .filter(|r| r.parent.is_none() && r.provenance.is_empty())
        .filter_map(|r| r.source_path.clone().map(|p| (r.id, p)))
        .collect();
    let mut txn = db.write();
    for (id, path) in ids {
        let bytes = std::fs::read(content.join(path)).unwrap();
        txn.append_provenance(
            id,
            ProvenanceEntry::new(
                ContentHash::of(&bytes),
                Origin::Human {
                    user: UserId::new("u:alice"),
                    tool: Some("blender".into()),
                },
                "CC0-1.0",
            ),
        );
    }
    txn.commit().unwrap();
}

/// The exit criterion: import, edit, hot reload, cook, ship; release refuses an unapproved
/// generated asset until a person approves it.
#[cfg(mesh)]
#[test]
fn content_round_trips_to_a_shipped_package() {
    let project = Project::new("ship");
    fill(&project);
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::pc_client();

    // Import and a development cook.
    cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    license_everything(&mut db, &project.content());

    // An agent-made prop arrives with generated provenance.
    let prop = tri_gltf().replace("tri.bin", "hook.bin");
    project.write("props/hook.gltf", prop.as_bytes());
    project.write("props/hook.bin", &tri_bin(3.0));
    assert!(cooker.register_sources(&mut db).unwrap().unread.is_empty());
    let hook = db.by_path("props/hook.gltf").unwrap();
    let mut txn = db.write();
    txn.append_provenance(
        hook,
        ProvenanceEntry::new(
            ContentHash::of(prop.as_bytes()),
            Origin::Generated {
                model: "model".into(),
                model_version: "1".into(),
                prompt_hash: ContentHash::of(b"a hook"),
                backend: "claude-code".into(),
                task: Some("T-40".into()),
                run: None,
            },
            "LicenseRef-Studio-Internal",
        ),
    );
    txn.commit().unwrap();

    // Edit and hot reload.
    let mut hot = HotReload::new(&cooker, target.clone());
    project.write("data/tuning.ron", b"(speed: 9)");
    let changes = hot.poll(&cooker, &mut db, None, Instant::now()).unwrap();
    assert_eq!(changes.len(), 1);
    license_everything(&mut db, &project.content());
    let tuning = db.by_path("data/tuning.ron").unwrap();
    let mut txn = db.write();
    txn.append_provenance(
        tuning,
        ProvenanceEntry::new(
            ContentHash::of(b"(speed: 9)"),
            Origin::Human {
                user: UserId::new("u:alice"),
                tool: None,
            },
            "CC0-1.0",
        ),
    );
    txn.commit().unwrap();

    // Release refuses the unapproved generated prop.
    let out = project.0.join("ship");
    let err = cooker
        .cook(&mut db, &target, CookMode::Release, Some(&out))
        .unwrap_err();
    let AssetError::Blocked(lines) = &err else {
        panic!("{err}")
    };
    assert!(
        lines
            .iter()
            .any(|l| l.contains("props/hook.gltf") && l.contains("T-40")),
        "{lines:?}"
    );
    assert!(!out.join("pc-client/content.mpak").exists());

    // A person approves it on the board; the release cook ships.
    let mut txn = db.write();
    txn.approve(hook, ContentHash::of(prop.as_bytes()), UserId::new("u:bob"));
    txn.commit().unwrap();
    let report = cooker
        .cook(&mut db, &target, CookMode::Release, Some(&out))
        .unwrap();
    let package = report.package.clone().unwrap();
    assert!(report.manifest.as_ref().unwrap().is_file());

    // Mount the package and read the edited data back.
    let vfs = Vfs::new();
    vfs.mount(
        Box::new(PackageMount::open(&package, VerifyMode::Always).unwrap()),
        euc_io::priority::BASE,
    );
    assert_eq!(vfs.read("data/tuning.ron").unwrap(), b"(speed: 9)");
    for artifact in report.artifacts() {
        assert_eq!(vfs.read_asset(artifact.id, 0).unwrap(), artifact.bytes);
    }
    let manifest = std::fs::read_to_string(report.manifest.unwrap()).unwrap();
    assert!(manifest.contains("props/hook.gltf"));
}

/// Budgets see the extracted metrics; a playtest cook writes the package and the licence
/// report while reporting what would block a release.
#[cfg(mesh)]
#[test]
fn playtest_cooks_check_budgets_and_report_licences() {
    let project = Project::new("playtest");
    fill(&project);
    project.write("fonts/Display.ttf", b"font bytes");
    std::fs::create_dir_all(project.0.join("assetdb")).unwrap();
    std::fs::write(
        project.0.join(euc_asset_db::BUDGET_PROFILES_PATH),
        r#"[
            (name: "sound", asset_types: ["euc.audio"], limits: [("audio_seconds", 1.0)]),
            (name: "rig", asset_types: ["euc.scene"], paths: ["chars/"], limits: [("bones", 1.0)], severity: Warning),
            (name: "data", asset_types: ["euc.data"], limits: [("source_bytes", 4.0)], severity: Warning),
        ]"#,
    )
    .unwrap();
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::pc_client();
    let report = cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    let metric = |path: &str, key: &str| {
        db.get(db.by_path(path).unwrap())
            .unwrap()
            .metric(key)
            .unwrap_or_else(|| panic!("{path} has no {key}"))
    };
    let blip = metric("sounds/blip.wav", euc_asset_db::metrics::AUDIO_SECONDS);
    assert!((blip - 2.0 / 48_000.0).abs() < 1e-9, "{blip}");
    assert_eq!(metric("chars/rig.glb", euc_asset_db::metrics::BONES), 2.0);
    assert_eq!(
        metric("data/tuning.ron", euc_asset_db::metrics::SOURCE_BYTES),
        10.0
    );
    assert_eq!(
        metric("textures/wall.png", euc_asset_db::metrics::HEIGHT),
        4.0
    );
    let budget: Vec<String> = report
        .validation
        .results
        .iter()
        .filter(|r| r.rule == "budget.profile")
        .map(|r| r.message.clone())
        .collect();
    assert_eq!(budget.len(), 2, "{budget:?}");
    assert!(budget
        .iter()
        .any(|m| m.contains("bones 2 is over 1 (budget profile rig)")));
    assert!(budget.iter().any(|m| m.contains("profile data")));

    // Third-party bytes from a list, and a font beside them, all unapproved.
    license_everything(&mut db, &project.content());
    let font = db
        .ensure_source(
            "fonts/Display.ttf",
            types::FILE,
            euc_asset_db::ImporterMeta {
                name: "file".into(),
                version: 1,
                ..Default::default()
            },
        )
        .unwrap();
    let blip = db.by_path("sounds/blip.wav").unwrap();
    let mut txn = db.write();
    for (id, bytes) in [(font, b"font bytes".to_vec()), (blip, wav(1000))] {
        let mut entry = ProvenanceEntry::new(
            ContentHash::of(&bytes),
            Origin::ThirdParty {
                source_url: "https://kenney.nl/assets/interface-sounds".into(),
                vendor: Some("kenney.nl".into()),
            },
            "CC0-1.0",
        );
        entry.attribution = Some("Kenney".into());
        txn.append_provenance(id, entry);
    }
    txn.commit().unwrap();

    // Release refuses; playtest ships and says why release would not.
    let out = project.0.join("out");
    let err = cooker
        .cook(&mut db, &target, CookMode::Release, Some(&out))
        .unwrap_err();
    let AssetError::Blocked(lines) = &err else {
        panic!("{err}")
    };
    assert!(lines
        .iter()
        .any(|l| l.contains("sounds/blip.wav") && l.contains("provenance.third_party")));
    assert!(lines.iter().any(|l| l.contains("fonts/Display.ttf")));
    let report = cooker
        .cook(&mut db, &target, CookMode::Playtest, Some(&out))
        .unwrap();
    assert!(report.package.as_ref().unwrap().is_file());
    let json = std::fs::read_to_string(report.licences.as_ref().unwrap()).unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
    let row = |asset: &str| {
        rows.iter()
            .find(|row| row["asset"] == asset)
            .unwrap_or_else(|| panic!("no row for {asset}"))
    };
    assert_eq!(row("sounds/blip.wav")["licence"], "CC0-1.0");
    assert_eq!(row("sounds/blip.wav")["attribution"], "Kenney");
    assert_eq!(row("sounds/blip.wav")["cooked"], true);
    // The font has an asset record, so it is packed as it is.
    assert_eq!(row("fonts/Display.ttf")["cooked"], true);
    let vfs = Vfs::new();
    vfs.mount(
        Box::new(PackageMount::open(report.package.as_ref().unwrap(), VerifyMode::Always).unwrap()),
        euc_io::priority::BASE,
    );
    assert_eq!(vfs.read("fonts/Display.ttf").unwrap(), b"font bytes");
    assert_eq!(row("data/tuning.ron")["origin"], "person u:alice");
    let md = std::fs::read_to_string(out.join("pc-client").join(crate::LICENCE_REPORT_MD)).unwrap();
    assert!(md.contains("## Ship-blockers (2)"), "{md}");

    // A playtest still refuses an error.
    project.write("data/broken.ron", b"(speed: ");
    let err = cooker
        .cook(
            &mut db,
            &target,
            CookMode::Playtest,
            Some(&project.0.join("out2")),
        )
        .unwrap_err();
    assert!(err.to_string().contains("data/broken.ron"), "{err}");
}

/// A scene's triangles as position triples, sorted, so two vertex orders compare.
#[cfg(mesh)]
fn triangles(mesh: &crate::MeshIr) -> Vec<[[u32; 3]; 3]> {
    let mut out: Vec<[[u32; 3]; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|tri| tri.map(|i| mesh.positions[i as usize].map(f32::to_bits)))
        .collect();
    out.sort();
    out
}

/// Release packages compress their blocks at `io.zstd_level` (IO-05): cooking twice, with any
/// number of workers, gives the same bytes; the level is in the build id; level 0 stores every
/// block raw.
#[cfg(mesh)]
#[test]
fn release_packages_compress_and_cook_identically() {
    use euc_io::package::{Codec, PackageReader};

    let project = Project::new("zstd");
    fill(&project);
    // Enough repetitive data that blocks compress.
    let rows: Vec<String> = (0..4000).map(|i| format!("(row: {i}, speed: 3)")).collect();
    let table = format!("[\n{}\n]", rows.join(",\n"));
    project.write("data/table.ron", table.as_bytes());
    let cook = |level: u8, workers: usize, name: &str| {
        let settings = PipelineSettings {
            local_parallelism: workers as u32,
            hot_reload_debounce_ms: 0,
            ddc_local_max_gb: 1,
            ..PipelineSettings::default()
        };
        let mut cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
        cooker.set_zstd_level(level);
        let out = project.0.join(name);
        cooker
            .cook(
                &mut project.db(),
                &CookTarget::editor(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        out.join("editor").join(crate::PACKAGE_FILE)
    };
    let first = cook(9, 1, "a");
    let second = cook(9, 4, "b");
    assert_eq!(
        std::fs::read(&first).unwrap(),
        std::fs::read(&second).unwrap(),
        "a cook is byte-identical, whatever its workers"
    );
    let reader = PackageReader::open(&first, VerifyMode::Always).unwrap();
    assert!(reader.blocks().iter().any(|b| b.codec == Codec::Zstd as u8));
    assert!(reader.verify_all().unwrap().ok());
    let raw_path = cook(0, 2, "c");
    let raw = PackageReader::open(&raw_path, VerifyMode::Always).unwrap();
    assert!(raw.blocks().iter().all(|b| b.codec == Codec::Raw as u8));
    assert_ne!(
        raw.header().build_id,
        reader.header().build_id,
        "the level is in the build id"
    );
    assert_ne!(
        PackageReader::open(&cook(3, 2, "d"), VerifyMode::Never)
            .unwrap()
            .header()
            .build_id,
        reader.header().build_id
    );
    // Both load the same content.
    for path in [&first, &raw_path] {
        let content =
            crate::content::Content::open(crate::content::ContentSource::Package(path.clone()))
                .unwrap();
        assert_eq!(content.read("data/table.ron").unwrap(), table.as_bytes());
        assert_eq!(content.read("data/tuning.ron").unwrap(), b"(speed: 3)");
    }
}

/// IO-12: a package opened with a job system decodes its reads on jobs, never on the IO
/// threads, and loads the same content as one opened without.
#[cfg(mesh)]
#[test]
fn content_package_reads_decode_on_jobs() {
    use crate::content::{Content, ContentSource};

    let project = Project::new("decode_jobs");
    fill(&project);
    // A smooth gradient, so its texels compress.
    let texels: Vec<u8> = (0..256 * 256u32)
        .flat_map(|i| [(i % 256) as u8, (i / 256) as u8, 128, 255])
        .collect();
    project.write("textures/big.png", &encode_png(256, 256, &texels).unwrap());
    let rows: Vec<String> = (0..4000).map(|i| format!("(row: {i}, speed: 3)")).collect();
    project.write(
        "data/table.ron",
        format!("[\n{}\n]", rows.join(",\n")).as_bytes(),
    );
    let mut cooker = project.cooker();
    cooker.set_zstd_level(9);
    let out = project.0.join("out");
    cooker
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    let source = ContentSource::at(out.join("editor"));
    let plain = Content::open(source.clone()).unwrap();
    let jobs = std::sync::Arc::new(euc_kernel::JobSystem::new(4));
    let on_jobs = Content::open_with_jobs(source, &euc_io::IoSettings::default(), jobs).unwrap();
    assert_eq!(
        on_jobs.texture("textures/big.png").unwrap(),
        plain.texture("textures/big.png").unwrap()
    );
    assert_eq!(
        on_jobs.scene("props/tri.gltf").unwrap(),
        plain.scene("props/tri.gltf").unwrap()
    );
    assert_eq!(
        on_jobs.read("data/table.ron").unwrap(),
        plain.read("data/table.ron").unwrap()
    );
    let (jobs_stats, plain_stats) = (on_jobs.io().stats(), plain.io().stats());
    assert!(jobs_stats.decodes > 0, "{jobs_stats:?}");
    assert_eq!(jobs_stats.io_thread_decodes, 0);
    assert_eq!(plain_stats.io_thread_decodes, plain_stats.decodes);
    assert!(plain_stats.decodes > 0);
}

/// A glTF that holds only joints and clips, with no mesh and no skin, cooks and loads from the
/// package with its nodes and clips (ANIM-34).
#[cfg(mesh)]
#[test]
fn a_file_of_only_animation_cooks_and_loads() {
    use crate::content::{Content, ContentSource};

    let bin: Vec<u8> = [0.0f32, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let json = r#"{"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
  "nodes": [{"name": "hips", "children": [1]}, {"name": "spine", "translation": [0, 1, 0]}],
  "animations": [{"name": "rise",
    "channels": [{"sampler": 0, "target": {"node": 1, "path": "translation"}}],
    "samplers": [{"input": 0, "output": 1}]}],
  "accessors": [
    {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [1]},
    {"bufferView": 1, "componentType": 5126, "count": 2, "type": "VEC3"}],
  "bufferViews": [{"buffer": 0, "byteLength": 8}, {"buffer": 0, "byteOffset": 8, "byteLength": 24}],
  "buffers": [{"byteLength": 32}]}"#;
    let project = Project::new("only-animation");
    project.write("anims/rise.glb", &crate::make_glb(json.as_bytes(), &bin));
    let out = project.0.join("out");
    let mut db = project.db();
    let target = CookTarget::editor();
    let cooker = project.cooker();
    cooker
        .cook(&mut db, &target, CookMode::Playtest, Some(&out))
        .unwrap();
    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("editor"))).unwrap();
    let (a, b) = (
        folder.scene("anims/rise.glb").unwrap(),
        package.scene("anims/rise.glb").unwrap(),
    );
    assert_eq!(a.nodes, b.nodes);
    assert!(b.skins.is_empty() && b.meshes.is_empty());
    let clip = &b.animations[0];
    assert_eq!((clip.name.as_str(), clip.duration), ("rise", 1.0));
    assert_eq!(clip.channels[0].node, 1);
}

/// The same calls load the same content from the project's folder and from the cook's package:
/// scenes with every part, standalone textures, sounds, data and plain files. The package
/// carries no source a scene read (a glTF's buffer), and the cook copies the notices.
#[cfg(mesh)]
#[test]
fn content_loads_the_same_from_its_folder_and_its_package() {
    use crate::content::{Content, ContentSource};
    use crate::ir::TextureSource;

    let project = Project::new("content");
    fill(&project);
    project.write("fonts/Display.ttf", b"font bytes");
    project.write("chars/LICENSE_rig.txt", b"CC0 1.0\n");
    project.write("assets.json", b"{\"files\": []}\n");
    let cooker = project.cooker();
    let mut db = project.db();
    db.ensure_source(
        "fonts/Display.ttf",
        types::FILE,
        euc_asset_db::ImporterMeta {
            name: "file".into(),
            version: 1,
            ..Default::default()
        },
    )
    .unwrap();
    let out = project.0.join("out");
    let report = cooker
        .cook(
            &mut db,
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert_eq!(report.notices, ["assets.json", "chars/LICENSE_rig.txt"]);
    let notices = out.join("editor").join(crate::NOTICES_DIR);
    assert_eq!(
        std::fs::read(notices.join("chars/LICENSE_rig.txt")).unwrap(),
        b"CC0 1.0\n"
    );

    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("editor"))).unwrap();
    assert!(package.is_cooked() && !folder.is_cooked());
    assert_eq!(
        package.source(),
        Some(&ContentSource::Package(out.join("editor/content.mpak")))
    );
    for content in [&folder, &package] {
        assert_eq!(content.read("data/tuning.ron").unwrap(), b"(speed: 3)");
        assert_eq!(content.text("fonts/Display.ttf").unwrap(), "font bytes");
        let err = content.read("chars/rig.glb").unwrap_err().to_string();
        assert!(err.contains("Content::scene"), "{err}");
        assert!(content.scene("data/tuning.ron").is_err());
        assert!(content.read("missing.ron").is_err());
        assert!(content.exists("sounds/blip.wav") && !content.exists("missing.ron"));
    }
    assert!(folder.exists("props/tri.bin") && !package.exists("props/tri.bin"));
    // The package holds PCM16 `EAM1` media, whose full scale is 32767 where a WAV's is 32768,
    // so the samples agree to within one step.
    let (loose, cooked) = (
        folder.sound("sounds/blip.wav").unwrap(),
        package.sound("sounds/blip.wav").unwrap(),
    );
    assert_eq!(
        (loose.sample_rate, loose.channels, loose.samples.len()),
        (cooked.sample_rate, cooked.channels, cooked.samples.len())
    );
    assert!(loose
        .samples
        .iter()
        .zip(&cooked.samples)
        .all(|(a, b)| (a - b).abs() <= 1.0 / 32767.0));
    for (path, srgb) in [("textures/wall.png", true), ("textures/wall_n.png", false)] {
        let (a, b) = (
            folder.texture(path).unwrap(),
            package.texture(path).unwrap(),
        );
        assert_eq!(a, b, "{path}");
        assert_eq!(a.srgb, srgb, "{path}");
    }

    let (a, b) = (
        folder.scene("chars/rig.glb").unwrap(),
        package.scene("chars/rig.glb").unwrap(),
    );
    assert_eq!(a.name, b.name);
    assert_eq!(a.nodes, b.nodes);
    assert_eq!(a.roots, b.roots);
    assert_eq!(a.materials, b.materials);
    assert_eq!(a.skins, b.skins);
    assert_eq!(a.textures, b.textures);
    let TextureSource::Embedded(image) = &b.textures[0].source else {
        panic!("the rig's texture is embedded")
    };
    assert!(image.srgb, "base colour is sRGB");
    assert_eq!(a.meshes.len(), b.meshes.len());
    for (m, n) in a.meshes.iter().zip(&b.meshes) {
        assert_eq!(triangles(m), triangles(n));
        assert_eq!(m.submeshes, n.submeshes);
        assert_eq!(m.vertex_count(), n.vertex_count());
    }
    // Clips come back as keys at the cook's sample rate, within its tolerance.
    assert_eq!(a.animations.len(), b.animations.len());
    for (clip, cooked) in a.animations.iter().zip(&b.animations) {
        assert_eq!((&clip.name, clip.duration), (&cooked.name, cooked.duration));
        for (c, k) in clip.channels.iter().zip(&cooked.channels) {
            assert_eq!((c.node, c.path), (k.node, k.path));
            for frame in 0..=30 {
                let t = frame as f32 / 30.0;
                for (x, y) in c.sample(t).iter().zip(k.sample(t)) {
                    assert!((x - y).abs() < 2e-4, "{} at {t}: {x} {y}", clip.name);
                }
            }
        }
    }
    // A glTF whose buffer is its own file loads from both.
    let (a, b) = (
        folder.scene("props/tri.gltf").unwrap(),
        package.scene("props/tri.gltf").unwrap(),
    );
    assert_eq!(triangles(&a.meshes[0]), triangles(&b.meshes[0]));
    assert!(package.io().stats().completed > 0);

    // The cook's registry has every packaged artifact with its type, and the package reads by
    // id through it with no path lookup.
    let registry_path = report
        .registry
        .clone()
        .expect("a registry beside the package");
    assert_eq!(registry_path, out.join("editor").join(crate::REGISTRY_FILE));
    let registry = euc_asset_db::RuntimeRegistry::open(&registry_path).unwrap();
    assert_eq!(registry.len(), report.artifacts().count());
    for artifact in report.artifacts() {
        let entry = registry.resolve(artifact.id).expect("packed");
        assert_eq!(
            registry.type_of(artifact.id),
            Some(artifact.type_id.as_str())
        );
        assert_eq!(
            entry.flags.contains(euc_asset_db::EntryFlags::SUB_ASSET),
            artifact.sub_path.is_some()
        );
        assert_eq!(package.resolve(artifact.id), Some(entry));
    }
    let tuning = report
        .sources
        .iter()
        .find(|s| s.path == "data/tuning.ron")
        .map(|s| s.id)
        .unwrap();
    assert_eq!(package.read_id(tuning).unwrap(), b"(speed: 3)");
    assert!(package.read_id(AssetId(7)).is_err());
    assert!(folder.read_id(tuning).is_err() && folder.resolve(tuning).is_none());
    let header =
        euc_io::package::PackageReader::open(&out.join("editor/content.mpak"), VerifyMode::Never)
            .unwrap()
            .header()
            .clone();
    assert_eq!(registry.packages(), &[header.build_id]);

    // A registry from another cook beside the package refuses the open.
    let stale = project.0.join("stale");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::copy(out.join("editor/content.mpak"), stale.join("content.mpak")).unwrap();
    let mut other = euc_asset_db::RegistryWriter::new();
    let hint = other.package(header.build_id ^ 1).unwrap();
    other
        .add(
            tuning,
            "euc.data",
            euc_asset_db::EntryFlags::default(),
            hint,
        )
        .unwrap();
    other.write_to(&stale.join(crate::REGISTRY_FILE)).unwrap();
    let err = Content::open(ContentSource::at(&stale))
        .err()
        .expect("a stale registry is refused")
        .to_string();
    assert!(err.contains("lists packages"), "{err}");

    // A registry that layers two packages: an id in the other one is not read from this one
    // (ADB-09, `read_id`'s "in another package" path), and this package's ids still read.
    let layered = project.0.join("layered");
    std::fs::create_dir_all(&layered).unwrap();
    std::fs::copy(
        out.join("editor/content.mpak"),
        layered.join("content.mpak"),
    )
    .unwrap();
    let mut both = euc_asset_db::RegistryWriter::new();
    let dlc = both.package(header.build_id ^ 1).unwrap();
    let base = both.package(header.build_id).unwrap();
    let elsewhere = AssetId(0x0190_0000_0000_7000_8000_0000_0000_0d1c);
    for (id, hint) in [(tuning, base), (elsewhere, dlc)] {
        both.add(id, "euc.data", euc_asset_db::EntryFlags::default(), hint)
            .unwrap();
    }
    both.write_to(&layered.join(crate::REGISTRY_FILE)).unwrap();
    let layered = Content::open(ContentSource::at(&layered)).unwrap();
    assert_eq!(layered.read_id(tuning).unwrap(), b"(speed: 3)");
    let err = layered.read_id(elsewhere).unwrap_err().to_string();
    assert!(err.contains("in another package"), "{err}");

    // No source: every load says so.
    let none = Content::empty();
    assert!(none
        .read("data/tuning.ron")
        .unwrap_err()
        .to_string()
        .contains("no content source"));
}

#[cfg(mesh)]
#[test]
fn cooked_scene_records_round_trip_and_refuse_version_one() {
    use crate::cook::{CookedScene, CookedSceneTexture};
    use crate::ir::{NodeIr, TextureUsage};

    let scene = CookedScene {
        name: "s".into(),
        nodes: vec![
            NodeIr {
                name: "root".into(),
                children: vec![1],
                ..NodeIr::default()
            },
            NodeIr {
                name: "body".into(),
                parent: Some(0),
                mesh: Some(0),
                ..NodeIr::default()
            },
        ],
        roots: vec![0],
        meshes: vec![AssetId::from_path("m")],
        materials: vec![AssetId::from_path("mat")],
        textures: vec![CookedSceneTexture {
            name: "wall".into(),
            usage: TextureUsage::Linear,
            id: AssetId::from_path("textures/wall.png"),
            external: Some("textures/wall.png".into()),
        }],
        skins: Vec::new(),
        animations: Vec::new(),
    };
    let bytes = scene.encode();
    assert_eq!(CookedScene::decode(&bytes).unwrap(), scene);
    for cut in 0..bytes.len() {
        assert!(CookedScene::decode(&bytes[..cut]).is_err());
    }
    let mut bad = scene.clone();
    bad.nodes[1].mesh = Some(1);
    assert!(CookedScene::decode(&bad.encode()).is_err());
    let mut old = bytes.clone();
    old[4] = 1;
    let err = CookedScene::decode(&old).unwrap_err().to_string();
    assert!(err.contains("cook the content again"), "{err}");
}

/// A triangle glTF whose material samples `gone.png`, which is not there.
#[cfg(mesh)]
fn gltf_with_missing_image() -> &'static str {
    r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"tri.bin","byteLength":36}],
"bufferViews":[{"buffer":0,"byteLength":36}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
"images":[{"uri":"gone.png"}],"textures":[{"source":0}],
"materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],
"meshes":[{"name":"tri","primitives":[{"attributes":{"POSITION":0},"material":0}]}],
"nodes":[{"name":"tri","mesh":0}]}"#
}

#[cfg(mesh)]
#[test]
fn missing_texture_gets_placeholder_in_dev() {
    let project = Project::new("placeholder");
    project.write("wall.gltf", gltf_with_missing_image().as_bytes());
    project.write("tri.bin", &tri_bin(1.0));
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cooker
        .cook(
            &mut db,
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap();
    let wall = report
        .sources
        .iter()
        .find(|s| s.path == "wall.gltf")
        .unwrap();
    assert!(
        wall.warnings
            .iter()
            .any(|w| w.contains("gone.png is missing")),
        "{:?}",
        wall.warnings
    );

    let content = crate::Content::open(crate::ContentSource::Folder(project.content())).unwrap();
    assert!(content.placeholders());
    let scene = content.scene("wall.gltf").unwrap();
    let crate::ir::TextureSource::External(path) = &scene.textures[0].source else {
        panic!("an external texture")
    };
    let texture = content.texture(path).unwrap();
    assert_eq!(texture, crate::placeholder_texture("gone"));
    let missing_scene = content.scene("props/nothing.gltf").unwrap();
    assert_eq!(missing_scene.triangle_count(), 12);
    let sounds = content.sounds(&["sounds/none.wav"]).unwrap();
    assert_eq!(sounds[0], crate::placeholder_sound());
    let served: Vec<String> = content
        .placeholders_served()
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    assert_eq!(
        served,
        ["gone.png", "props/nothing.gltf", "sounds/none.wav"]
    );
    // A scene the game can't go on without fails by name, and serves no placeholder.
    let missing = content.require_scene("props/nothing.gltf").unwrap_err();
    assert!(
        missing.to_string().contains("props/nothing.gltf"),
        "{missing}"
    );
    assert_eq!(content.placeholders_served().len(), 3);
    // Calling the wrong method is still an error, and so is anything with placeholders off.
    assert!(content.texture("wall.gltf").is_err());
    let mut strict = crate::Content::open(crate::ContentSource::Folder(project.content())).unwrap();
    strict.set_placeholders(false);
    assert!(strict.texture("gone.png").is_err());
}

#[cfg(mesh)]
#[test]
fn release_cook_refuses_missing() {
    let project = Project::new("refuse-missing");
    project.write("wall.gltf", gltf_with_missing_image().as_bytes());
    project.write("tri.bin", &tri_bin(1.0));
    let cooker = project.cooker();
    let mut db = project.db();
    let out = project.0.join("ship");
    for mode in [CookMode::Playtest, CookMode::Release] {
        let err = cooker
            .cook(&mut db, &CookTarget::pc_client(), mode, Some(&out))
            .unwrap_err();
        let AssetError::Blocked(lines) = &err else {
            panic!("{err}")
        };
        assert_eq!(lines, &["wall.gltf: gone.png is missing"]);
    }
    assert!(!out.join("pc-client/content.mpak").exists());
}

#[cfg(mesh)]
#[test]
fn cook_respects_memory_cap() {
    let gate = crate::MemoryGate::new(100);
    // This thread holds 60 of the 100 bytes, so a second 60-byte step has to wait for it.
    let permit = gate.acquire(60);
    std::thread::scope(|scope| {
        let second = scope.spawn(|| {
            let _permit = gate.acquire(60);
            // It got in only once the first step had let go: its own 60 bytes are all that
            // is held, so the peak never passed 60.
            gate.stats()
        });
        // The gate counts a wait under its lock just before the step blocks, and the step
        // cannot get in while `permit` is held, so this ends when it is waiting, however the
        // threads are scheduled.
        while gate.stats().waits == 0 {
            // A gate that lets the step in early never counts a wait: fail here, not hang.
            assert!(
                !second.is_finished(),
                "the second 60-byte step got in while 60 of 100 were held: {:?}",
                gate.stats()
            );
            std::thread::yield_now();
        }
        assert!(!second.is_finished());
        drop(permit);
        let stats = second.join().unwrap();
        assert_eq!((stats.peak, stats.waits), (60, 1));
    });
    // Two 60-byte steps never ran together under a 100-byte cap: the second waited its turn.
    let stats = gate.stats();
    assert_eq!(stats.peak, 60);
    assert_eq!(stats.waits, 1, "{stats:?}");
    // A step larger than the cap still runs, alone.
    drop(gate.acquire(150));
    assert_eq!(gate.stats().peak, 150);
    // The cooker sizes its gate from cook.max_memory_gb.
    let project = Project::new("memory");
    fill(&project);
    let settings = PipelineSettings {
        local_parallelism: 2,
        max_memory_gb: 1,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
    let mut db = project.db();
    cooker
        .cook(
            &mut db,
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap();
    let memory = cooker.memory_stats();
    assert!(memory.peak > 0 && memory.peak <= 1 << 30, "{memory:?}");
}

#[cfg(mesh)]
#[test]
fn verify_sample_rechecks_fraction() {
    let project = Project::new("verify");
    fill(&project);
    let cook = |pct: u32| {
        let settings = PipelineSettings {
            local_parallelism: 2,
            verify_sample_pct: pct,
            ..PipelineSettings::default()
        };
        let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
        let mut db = project.db();
        cooker
            .cook(
                &mut db,
                &CookTarget::pc_client(),
                CookMode::Development,
                None,
            )
            .unwrap()
    };
    let none = cook(0);
    assert!(none.sources.iter().all(|s| s.verified.is_none()));
    // Every source cooked twice, the second time past a warm cache, gives the same bytes.
    let all = cook(100);
    assert!(
        all.sources.iter().all(|s| s.verified == Some(true)),
        "{:?}",
        all.sources
            .iter()
            .map(|s| (&s.path, s.verified))
            .collect::<Vec<_>>()
    );
    assert!(all.errors().is_empty());
    // A share picks the same sources every time, by their ids.
    let half: Vec<bool> = cook(50)
        .sources
        .iter()
        .map(|s| s.verified.is_some())
        .collect();
    let again: Vec<bool> = cook(50)
        .sources
        .iter()
        .map(|s| s.verified.is_some())
        .collect();
    assert_eq!(half, again);
    // Asking for a farm fails while there is none.
    let farm = PipelineSettings {
        execution: crate::CookExecution::Farm,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(&project.0, &project.content(), farm).unwrap();
    let err = cooker
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap_err();
    assert!(err.to_string().contains("no cook farm"), "{err}");
}

#[cfg(mesh)]
#[test]
fn jpeg_ktx2_and_obj_cook() {
    let project = Project::new("formats");
    let rgba: Vec<u8> = (0..16 * 16).flat_map(|i| [i as u8, 128, 64, 255]).collect();
    project.write(
        "textures/photo.jpg",
        &crate::encode_jpeg(16, 16, &rgba, 90).unwrap(),
    );
    let texture = crate::TextureIr {
        name: "bricks".into(),
        width: 16,
        height: 16,
        pixels: crate::Pixels::Rgba8(rgba.clone()),
        srgb: true,
    };
    let bc7 = crate::cook_texture(
        &texture,
        crate::TextureUsage::Color,
        crate::Compression::Block,
        true,
    )
    .unwrap();
    project.write("textures/bricks.ktx2", &crate::encode_ktx2(&bc7).unwrap());
    project.write(
        "props/crate.obj",
        b"mtllib crate.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
          usemtl wood\nf 1/1 2/2 3/3 4/4\n",
    );
    project.write(
        "props/crate.mtl",
        b"newmtl wood\nKd 0.5 0.4 0.3\nmap_Kd photo.jpg\n",
    );
    project.write(
        "props/photo.jpg",
        &crate::encode_jpeg(16, 16, &rgba, 90).unwrap(),
    );
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cooker
        .cook(&mut db, &CookTarget::editor(), CookMode::Development, None)
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());

    let photo = CookedTexture::decode(&artifact(&report, "textures/photo.jpg").bytes).unwrap();
    assert_eq!((photo.width, photo.height), (16, 16));
    assert_eq!(photo.format, TextureFormat::Rgba8Srgb);

    // The KTX2's BC7 levels pass through as they are.
    let bricks = CookedTexture::decode(&artifact(&report, "textures/bricks.ktx2").bytes).unwrap();
    assert_eq!(bricks.format, TextureFormat::Bc7Srgb);
    assert_eq!(bricks.mips, bc7.mips);

    let crate_scene = report
        .sources
        .iter()
        .find(|s| s.path == "props/crate.obj")
        .unwrap();
    let mesh = crate_scene
        .artifacts
        .iter()
        .find(|a| a.type_id == types::MESH)
        .unwrap();
    assert_eq!(decode_cooked_mesh(&mesh.bytes).unwrap().triangle_count(), 2);
    assert!(crate_scene
        .artifacts
        .iter()
        .any(|a| a.type_id == types::MATERIAL));
    // The material file and its texture are dependencies of the scene.
    let obj = db.by_path("props/crate.obj").unwrap();
    for dep in ["props/crate.mtl", "props/photo.jpg"] {
        let id = db.by_path(dep).unwrap();
        assert!(
            db.graph()
                .dependents(id, euc_asset_db::EdgeMask::ALL)
                .contains(&obj),
            "{dep}"
        );
    }
}

#[cfg(mesh)]
#[test]
fn content_returns_cooked_bc7_blocks() {
    use crate::content::{Content, ContentSource};
    use crate::Pixels;
    let project = Project::new("blocks");
    let texels: Vec<u8> = (0..8 * 8)
        .flat_map(|i| [(i * 4) as u8, 255 - (i * 3) as u8, (i * 7) as u8, 255])
        .collect();
    project.write("textures/wall.png", &encode_png(8, 8, &texels).unwrap());
    project.write("textures/wall_n.png", &encode_png(8, 8, &texels).unwrap());
    let cooker = project.cooker();
    let mut db = project.db();
    let out = project.0.join("out");
    cooker
        .cook(
            &mut db,
            &CookTarget::pc_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    let package = Content::open(ContentSource::at(out.join("pc-client"))).unwrap();
    for (path, format) in [
        ("textures/wall.png", TextureFormat::Bc7Srgb),
        ("textures/wall_n.png", TextureFormat::Bc5),
    ] {
        let cooked = package.cooked_texture(path).unwrap();
        assert_eq!(cooked.format, format, "{path}");
        assert_eq!((cooked.width, cooked.height), (8, 8));
        // 8x8, 4x4, 2x2 and 1x1: four 4x4 blocks, then one block each.
        let sizes: Vec<usize> = cooked.mips.iter().map(Vec::len).collect();
        assert_eq!(sizes, [64, 16, 16, 16], "{path}");
        // The blocks are what the image decodes from.
        let Pixels::Rgba8(decoded) = package.texture(path).unwrap().pixels else {
            panic!("8-bit");
        };
        assert_eq!(cooked.level_rgba8(0).unwrap(), decoded, "{path}");
    }

    // A folder image is not cooked: one level of 8-bit texels.
    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let image = folder.cooked_texture("textures/wall.png").unwrap();
    assert_eq!(image.format, TextureFormat::Rgba8Srgb);
    assert_eq!(image.mips, [texels]);
    assert_eq!(
        folder.cooked_texture("textures/wall_n.png").unwrap().format,
        TextureFormat::Rgba8
    );
    assert!(package.cooked_texture("missing.png").is_err());
}

/// IO-06: a release package splits a texture with mips above `cook.stream_tail_px` into
/// levels, its mip tail first. `Content` still reads it whole, reads only its tail for
/// streaming, and a level streamer brings the larger mips in by distance.
#[cfg(mesh)]
#[test]
fn large_textures_cook_into_mip_levels_that_stream() {
    use crate::content::{Content, ContentSource};
    use euc_io::package::PackageReader;
    use euc_io::{LevelEvent, LevelStreamer, StreamSettings, StreamSource, StreamView};
    let project = Project::new("mip-levels");
    let texels: Vec<u8> = (0..256 * 256)
        .flat_map(|i| [(i * 4) as u8, 255 - (i / 3) as u8, (i * 7) as u8, 255])
        .collect();
    project.write("textures/big.png", &encode_png(256, 256, &texels).unwrap());
    project.write(
        "textures/small.png",
        &encode_png(64, 64, &texels[..64 * 64 * 4]).unwrap(),
    );
    let cook = |tail_px: u32, name: &str| {
        let settings = PipelineSettings {
            local_parallelism: 2,
            hot_reload_debounce_ms: 0,
            ddc_local_max_gb: 1,
            stream_tail_px: tail_px,
            ..PipelineSettings::default()
        };
        let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
        let out = project.0.join(name);
        let report = cooker
            .cook(
                &mut project.db(),
                &CookTarget::pc_client(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        (report, out.join("pc-client"))
    };
    let (report, dir) = cook(128, "split");
    let whole = crate::texture::CookedTexture::decode(&artifact(&report, "textures/big.png").bytes)
        .unwrap();
    assert_eq!(whole.mips.len(), 9, "256 down to 1");
    let reader = PackageReader::open(&dir.join(crate::PACKAGE_FILE), VerifyMode::Always).unwrap();
    let big = reader.lookup_path("textures/big.png").unwrap();
    let small = reader.lookup_path("textures/small.png").unwrap();
    // 128 and below in the tail, then 256 on its own.
    assert_eq!(reader.levels(big).unwrap().len(), 2);
    assert_eq!(reader.levels(small).unwrap().len(), 1);
    assert_eq!(
        reader.read_level(small, 0).unwrap(),
        artifact(&report, "textures/small.png").bytes,
        "a texture inside the tail keeps its bytes"
    );

    // Read whole, it is the texture the cook made.
    let content = Content::open(ContentSource::at(&dir)).unwrap();
    assert_eq!(content.cooked_texture("textures/big.png").unwrap(), whole);
    content.texture("textures/big.png").unwrap();
    // Read for streaming: the tail only, and what each level is.
    let streamed = content.streamed_texture("textures/big.png").unwrap();
    assert_eq!(streamed.id, Some(big));
    assert_eq!((streamed.tail.width, streamed.tail.height), (128, 128));
    assert_eq!(streamed.tail.mips, whole.mips[1..]);
    assert_eq!(streamed.level_sides, [128, 256]);
    let small_streamed = content.streamed_texture("textures/small.png").unwrap();
    assert_eq!(small_streamed.levels(), 1);
    assert!(small_streamed.asset([0.0; 3], 1.0, 4.0).is_none());

    // A streamer brings the full-size mip in up close and drops it far away.
    let mut streamer = LevelStreamer::new(StreamSettings::default());
    streamer.set_view(StreamView::default());
    let asset = streamed.asset([0.0; 3], 2.0, 4.0).unwrap();
    streamer.add(content.io(), asset).unwrap();
    let mut levels: Vec<Vec<u8>> = Vec::new();
    let run = |streamer: &mut LevelStreamer, x: f64, levels: &mut Vec<Vec<u8>>| {
        streamer.set_sources(&[StreamSource::at([x, 0.0, 0.0])]);
        // The service reads on its own threads: tick until nothing is in flight. The bound is
        // time, not a count of yields: under a loaded full gate, 1,000 yields ran out before the
        // reads did (RHI-40's parallel gate at 886453c8).
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            streamer.tick(content.io());
            for event in streamer.drain_events() {
                match event {
                    LevelEvent::Ready { level, bytes, .. } => {
                        assert_eq!(usize::from(level), levels.len());
                        levels.push(bytes);
                    }
                    LevelEvent::Dropped { level, .. } => levels.truncate(usize::from(level)),
                    LevelEvent::Failed { error, .. } => panic!("{error}"),
                }
            }
            if streamer.stats().in_flight == 0 {
                return;
            }
            std::thread::yield_now();
        }
        panic!("reads did not finish");
    };
    run(&mut streamer, 1000.0, &mut levels);
    assert_eq!(levels.len(), 1);
    assert_eq!(
        crate::texture::CookedTexture::from_stream_levels(&levels).unwrap(),
        streamed.tail
    );
    run(&mut streamer, 3.0, &mut levels);
    assert_eq!(levels.len(), 2);
    assert_eq!(
        crate::texture::CookedTexture::from_stream_levels(&levels).unwrap(),
        whole
    );
    run(&mut streamer, 1000.0, &mut levels);
    assert_eq!(levels.len(), 1);

    // A tail of 0 writes every texture as one level, under another build id.
    let (_, one) = cook(0, "whole");
    let reader_one =
        PackageReader::open(&one.join(crate::PACKAGE_FILE), VerifyMode::Always).unwrap();
    assert_eq!(reader_one.levels(big).unwrap().len(), 1);
    assert_ne!(reader_one.header().build_id, reader.header().build_id);
    let content = Content::open(ContentSource::at(&one)).unwrap();
    assert_eq!(content.cooked_texture("textures/big.png").unwrap(), whole);
    assert_eq!(
        content
            .streamed_texture("textures/big.png")
            .unwrap()
            .levels(),
        1
    );
}

/// A one-metre quad facing +Z drawn with an embedded `side`-pixel PNG as its base colour.
#[cfg(mesh)]
fn textured_quad_glb(side: u32) -> Vec<u8> {
    let texels: Vec<u8> = (0..side * side)
        .flat_map(|i| [(i * 5) as u8, 255 - (i / 7) as u8, (i * 3) as u8, 255])
        .collect();
    let positions: [[f32; 3]; 4] = [
        [-0.5, -0.5, 0.0],
        [0.5, -0.5, 0.0],
        [0.5, 0.5, 0.0],
        [-0.5, 0.5, 0.0],
    ];
    let uvs: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut view = |bin: &mut Vec<u8>, bytes: Vec<u8>| {
        let offset = bin.len();
        bin.extend_from_slice(&bytes);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{}}}"#,
            bytes.len()
        ));
        views.len() - 1
    };
    let p = view(
        &mut bin,
        positions
            .iter()
            .flatten()
            .flat_map(|x| x.to_le_bytes())
            .collect(),
    );
    let t = view(
        &mut bin,
        uvs.iter().flatten().flat_map(|x| x.to_le_bytes()).collect(),
    );
    let i = view(
        &mut bin,
        indices.iter().flat_map(|i| i.to_le_bytes()).collect(),
    );
    let png = view(&mut bin, encode_png(side, side, &texels).unwrap());
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"panel","mesh":0}}],
"meshes":[{{"name":"panel","primitives":[{{"attributes":{{"POSITION":0,"TEXCOORD_0":1}},"indices":2,"material":0}}]}}],
"materials":[{{"name":"painted","pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicFactor":0.0}}}}],
"textures":[{{"source":0}}],
"images":[{{"bufferView":{png},"mimeType":"image/png"}}],
"accessors":[
  {{"bufferView":{p},"componentType":5126,"count":4,"type":"VEC3","min":[-0.5,-0.5,0.0],"max":[0.5,0.5,0.0]}},
  {{"bufferView":{t},"componentType":5126,"count":4,"type":"VEC2"}},
  {{"bufferView":{i},"componentType":5125,"count":6,"type":"SCALAR"}}],
"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        views.join(","),
        bin.len()
    );
    crate::make_glb(json.as_bytes(), &bin)
}

/// IO-27: a cooked scene's embedded texture the release cook split into mip levels reads
/// whole through `Content::scene` (before, it came back as its mip tail), and as its tail with
/// its streaming record through `Content::streamed_scene`.
#[cfg(mesh)]
#[test]
fn a_scene_reads_its_split_textures_whole_or_streamed() {
    use crate::content::{Content, ContentSource};
    use crate::ir::{Pixels, TextureSource};
    let project = Project::new("scene-mip-levels");
    project.write("props/panel.glb", &textured_quad_glb(256));
    let settings = PipelineSettings {
        local_parallelism: 2,
        hot_reload_debounce_ms: 0,
        ddc_local_max_gb: 1,
        stream_tail_px: 128,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
    let out = project.0.join("split");
    cooker
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    let content = Content::open(ContentSource::at(out.join("pc-client"))).unwrap();
    let embedded = |source: &TextureSource| match source {
        TextureSource::Embedded(image) => image.clone(),
        TextureSource::External(path) => panic!("external {path}"),
    };

    let whole = content.scene("props/panel.glb").unwrap();
    let image = embedded(&whole.textures[0].source);
    assert_eq!((image.width, image.height), (256, 256));
    assert!(matches!(image.pixels, Pixels::Rgba8(_)));

    let streamed = content.streamed_scene("props/panel.glb").unwrap();
    let tail = embedded(&streamed.scene.textures[0].source);
    assert_eq!((tail.width, tail.height), (128, 128));
    let record = streamed.textures[0].as_ref().expect("the texture streams");
    assert_eq!(record.level_sides, [128, 256]);
    assert_eq!((record.tail.width, record.tail.height), (128, 128));
    assert!(record.asset([0.0; 3], 1.0, 1.0).is_some());
    // Everything else is the scene `Content::scene` reads.
    assert_eq!(streamed.scene.meshes, whole.meshes);
    assert_eq!(streamed.scene.materials, whole.materials);
}

/// A 16-bit WAV of a tone mix, `frames` long at `rate`, with the channels apart unless `same`.
fn tone_wav(frames: usize, rate: u32, channels: u16, same: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity(frames * usize::from(channels) * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(rate);
        for ch in 0..channels {
            let lift = if same { 0.0 } else { f64::from(ch) * 0.5 };
            let s = 0.3 * (std::f64::consts::TAU * 440.0 * t + lift).sin()
                + 0.2 * (std::f64::consts::TAU * 1500.0 * t).sin();
            data.extend(((s * 32767.0).round() as i16).to_le_bytes());
        }
    }
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(channels.to_le_bytes());
    b.extend(rate.to_le_bytes());
    b.extend((rate * u32::from(channels) * 2).to_le_bytes());
    b.extend((channels * 2).to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    b
}

/// Writes `path`'s `.meta` with these audio importer settings, before the database opens.
fn audio_meta(
    project: &Project,
    path: &str,
    settings: &[(&str, euc_reflect::settings::SettingValue)],
) {
    audio_meta_with_id(project, path, None, settings);
}

/// [`audio_meta`], with the asset's id given.
fn audio_meta_with_id(
    project: &Project,
    path: &str,
    id: Option<AssetId>,
    settings: &[(&str, euc_reflect::settings::SettingValue)],
) {
    let mut importer = euc_asset_db::ImporterMeta {
        name: "wav".into(),
        version: 2,
        ..Default::default()
    };
    for (key, value) in settings {
        importer.settings.insert((*key).into(), value.clone());
    }
    // Keep the asset's id when its sidecar exists, so only the settings change.
    let meta_path = project.content().join(format!("{path}.meta"));
    let id = id.unwrap_or_else(|| {
        std::fs::read_to_string(&meta_path)
            .ok()
            .map(|text| euc_asset_db::MetaFile::parse(&text, path).unwrap().id)
            .unwrap_or_else(AssetId::new_v7)
    });
    let meta = euc_asset_db::MetaFile::new(id, types::AUDIO, importer);
    meta.write(&meta_path).unwrap();
}

fn text(value: &str) -> euc_reflect::settings::SettingValue {
    euc_reflect::settings::SettingValue::Text(value.into())
}

fn cooked_format(report: &crate::CookReport, path: &str) -> euc_audio_codec::StreamFormat {
    euc_audio_codec::media_format(&artifact(report, path).bytes).unwrap()
}

#[test]
#[cfg_attr(miri, ignore)]
fn short_sounds_stay_pcm() {
    let project = Project::new("audio-short");
    project.write("sounds/click.wav", &tone_wav(24_000, 44_100, 2, false));
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let format = cooked_format(&report, "sounds/click.wav");
    assert_eq!(format.codec, euc_audio_codec::MediaCodec::Pcm16);
    // PCM keeps its own rate and channels.
    assert_eq!(
        (format.sample_rate, format.channels, format.frames),
        (44_100, 2, 24_000)
    );
}

/// The same sound as a WAV, FLAC, Ogg and MP3 file (AUD-28) cooks to media of one length, and a
/// loose file loads the same way. The FLAC's cooked bytes are the WAV's.
#[cfg(sounds)]
#[test]
#[cfg_attr(miri, ignore)]
fn every_sound_format_cooks_and_loads_loose() {
    let project = Project::new("audio-formats");
    let files: [(&str, &[u8]); 4] = [
        (
            "sounds/a.wav",
            include_bytes!("../tests/fixtures/sounds/two_tones.wav"),
        ),
        (
            "sounds/b.flac",
            include_bytes!("../tests/fixtures/sounds/two_tones.flac"),
        ),
        (
            "sounds/c.ogg",
            include_bytes!("../tests/fixtures/sounds/two_tones.ogg"),
        ),
        (
            "sounds/d.MP3",
            include_bytes!("../tests/fixtures/sounds/two_tones.mp3"),
        ),
    ];
    for (path, bytes) in files {
        project.write(path, bytes);
    }
    let cook = |project: &Project| {
        let (cooker, mut db) = (project.cooker(), project.db());
        cooker
            .cook(&mut db, &CookTarget::editor(), CookMode::Development, None)
            .unwrap()
    };
    let report = cook(&project);
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let loose =
        crate::content::Content::open(crate::content::ContentSource::Folder(project.content()))
            .unwrap();
    for (path, _) in files {
        let format = cooked_format(&report, path);
        assert_eq!(
            (format.sample_rate, format.channels, format.frames),
            (44_100, 2, 4_410),
            "{path}"
        );
        assert_eq!(loose.sound(path).unwrap().samples.len(), 8_820, "{path}");
    }
    assert_eq!(
        artifact(&report, "sounds/a.wav").bytes,
        artifact(&report, "sounds/b.flac").bytes
    );
    // A damaged file fails to cook, and the error names it.
    project.write("sounds/c.ogg", &files[2].1[..3_000]);
    let errors = format!("{:?}", cook(&project).errors());
    assert!(errors.contains("sounds/c.ogg"), "{errors}");
}

/// `snd.cook_opus: false` (AUD-12): long sounds cook to IMA ADPCM, and an asset that asks for
/// Opus fails to cook with a message naming the setting. Runs with and without `opus`.
#[test]
#[cfg_attr(miri, ignore)]
fn cook_opus_off_picks_adpcm_for_long_sounds() {
    let project = Project::new("audio-no-opus");
    project.write("sounds/wind.wav", &tone_wav(44_100 * 11, 44_100, 2, true));
    project.write("music/theme.wav", &tone_wav(4_410, 44_100, 1, false));
    audio_meta(&project, "music/theme.wav", &[("category", text("music"))]);
    project.write("sounds/click.wav", &tone_wav(4_410, 44_100, 1, false));
    let mut cooker = project.cooker();
    cooker.set_opus_settings(crate::audio_cook::OpusCookSettings {
        cook_opus: false,
        ..Default::default()
    });
    let report = cooker
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    for long in ["sounds/wind.wav", "music/theme.wav"] {
        assert_eq!(
            cooked_format(&report, long).codec,
            euc_audio_codec::MediaCodec::ImaAdpcm,
            "{long}"
        );
    }
    assert_eq!(
        cooked_format(&report, "sounds/click.wav").codec,
        euc_audio_codec::MediaCodec::Pcm16
    );
}

#[test]
#[cfg_attr(miri, ignore)]
fn cook_opus_off_rejects_an_opus_asset() {
    let settings = crate::audio_cook::AudioCookSettings {
        codec: crate::audio_cook::AudioCodecChoice::Opus,
        ..Default::default()
    };
    let opus = crate::audio_cook::OpusCookSettings {
        cook_opus: false,
        ..Default::default()
    };
    let wav = decode_wav(&tone_wav(4_800, 48_000, 1, false)).unwrap();
    let err = crate::audio_cook::cook_sound(&wav, &settings, &opus).unwrap_err();
    assert!(err.to_string().contains("snd.cook_opus"), "{err}");
    // The setting is read from the project's values, and only an off value shows in the key.
    let values = euc_reflect::settings::Values::from_ron("{\"snd.cook_opus\": false}").unwrap();
    let read = crate::audio_cook::OpusCookSettings::from_values(&values);
    assert!(!read.cook_opus);
    assert!(format!("{read:?}").contains("cook_opus"));
    let on = crate::audio_cook::OpusCookSettings::default();
    assert!(!format!("{on:?}").contains("cook_opus"));
}

/// A build without `opus` refuses a sound that resolves to Opus instead of cooking it as
/// something else, and still writes PCM and ADPCM.
#[test]
#[cfg(not(opus_encode))]
#[cfg_attr(miri, ignore)]
fn no_opus_build_refuses_opus_cook() {
    // A dev-dependency that turned Opus back on would make this test hollow, so it fails instead.
    const { assert!(!euc_audio_codec::OPUS, "this build links the Opus encoder") };
    let opus = crate::audio_cook::OpusCookSettings::default();
    let long = decode_wav(&tone_wav(48_000 * 11, 48_000, 1, false)).unwrap();
    let err = crate::audio_cook::cook_sound(&long, &Default::default(), &opus).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("format: {}", crate::audio_cook::NO_OPUS_COOK)
    );
    let short = decode_wav(&tone_wav(4_800, 48_000, 1, false)).unwrap();
    let pcm = crate::audio_cook::cook_sound(&short, &Default::default(), &opus).unwrap();
    assert_eq!(
        euc_audio_codec::media_format(&pcm).unwrap().codec,
        euc_audio_codec::MediaCodec::Pcm16
    );
}

#[test]
#[cfg(not(mesh))]
fn no_mesh_build_refuses_scenes() {
    use crate::content::{Content, ContentSource};
    // A dev-dependency that turned the importers back on would make this test hollow.
    const { assert!(!cfg!(mesh), "this build links the mesh importers") };
    let project = Project::new("no-mesh");
    project.write("meshes/tri.gltf", br#"{"asset":{"version":"2.0"}}"#);
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap();
    let source = report
        .sources
        .iter()
        .find(|s| s.path == "meshes/tri.gltf")
        .unwrap();
    let error = source.error.as_deref().unwrap_or_default();
    assert!(error.contains("`mesh` feature"), "{error}");
    // Dev content serves a placeholder for a scene it cannot import; without them it refuses.
    let mut content = Content::open(ContentSource::Folder(project.content())).unwrap();
    content.set_placeholders(false);
    let err = content.scene("meshes/tri.gltf").unwrap_err().to_string();
    assert!(err.contains("`mesh` feature"), "{err}");
}

#[test]
#[cfg(opus_encode)]
#[cfg_attr(miri, ignore)]
fn long_sounds_cook_to_opus() {
    let project = Project::new("audio-long");
    // 11 s at 44.1 kHz, past snd.opus_min_ms (10 s); its channels are identical.
    project.write("sounds/wind.wav", &tone_wav(44_100 * 11, 44_100, 2, true));
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let format = cooked_format(&report, "sounds/wind.wav");
    assert_eq!(format.codec, euc_audio_codec::MediaCodec::Opus);
    assert_eq!(format.sample_rate, 48_000);
    assert_eq!(format.frames, 48_000 * 11);
    assert_eq!(format.channels, 1, "dual mono cooks as mono");
    // Mono effects at 60% of snd.opus_sfx_kbps (58 kbps): far smaller than 16-bit PCM.
    let bytes = artifact(&report, "sounds/wind.wav").bytes.len();
    assert!(bytes < 48_000 * 11 * 2 / 8, "{bytes} bytes");
    let pcm = decode_audio(&artifact(&report, "sounds/wind.wav").bytes).unwrap();
    assert_eq!(pcm.samples.len(), 48_000 * 11);
}

#[test]
#[cfg(opus_encode)]
#[cfg_attr(miri, ignore)]
fn dialogue_cooks_to_opus_at_any_length() {
    let project = Project::new("audio-dialogue");
    project.write("vo/line.wav", &tone_wav(48_000, 48_000, 1, false));
    audio_meta(&project, "vo/line.wav", &[("category", text("dialogue"))]);
    project.write("sounds/forced.wav", &tone_wav(4_800, 48_000, 1, false));
    audio_meta(
        &project,
        "sounds/forced.wav",
        &[("codec", text("ima_adpcm"))],
    );
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    assert_eq!(
        cooked_format(&report, "vo/line.wav").codec,
        euc_audio_codec::MediaCodec::Opus
    );
    assert_eq!(
        cooked_format(&report, "sounds/forced.wav").codec,
        euc_audio_codec::MediaCodec::ImaAdpcm
    );
}

#[test]
#[cfg(opus_encode)]
#[cfg_attr(miri, ignore)]
fn audio_cache_key_tracks_settings_and_fingerprint() {
    let project = Project::new("audio-key");
    project.write("music/theme.wav", &tone_wav(48_000 * 2, 48_000, 2, false));
    audio_meta(
        &project,
        "music/theme.wav",
        &[
            ("category", text("music")),
            ("loop_start", euc_reflect::settings::SettingValue::Int(4800)),
        ],
    );
    let mut cooker = project.cooker();
    let cook = |cooker: &Cooker| {
        cooker
            .cook(
                &mut project.db(),
                &CookTarget::editor(),
                CookMode::Development,
                None,
            )
            .unwrap()
    };
    let first = cook(&cooker);
    let media = &artifact(&first, "music/theme.wav").bytes;
    let info = euc_audio_codec::OpusInfo::parse(media).unwrap();
    assert_eq!(info.loop_start, Some(4800));
    assert!(info.loop_entry_prepared);
    let again = cook(&cooker);
    assert_eq!(again.ddc.misses, 0, "unchanged settings hit the cache");
    // The project's music bitrate is part of the key.
    cooker.set_opus_settings(crate::audio_cook::OpusCookSettings {
        music_kbps: 96,
        ..Default::default()
    });
    let lower = cook(&cooker);
    assert_eq!(lower.ddc.misses, 1, "a new bitrate misses");
    assert!(artifact(&lower, "music/theme.wav").bytes.len() < media.len());
    // So are the asset's category, and the codec fingerprint and host maths.
    audio_meta(
        &project,
        "music/theme.wav",
        &[("category", text("ambience"))],
    );
    let ambience = cook(&cooker);
    assert_eq!(ambience.ddc.misses, 1, "a new category misses");
    assert_eq!(
        artifact(&ambience, "music/theme.wav").id,
        artifact(&first, "music/theme.wav").id
    );
    let key = crate::audio_cook::audio_host_key();
    assert!(key.contains(euc_audio_codec::FINGERPRINT));
    assert!(key.contains(crate::audio_cook::host_math_hex()));
    assert_eq!(first.host_math, crate::audio_cook::host_math_hex());
}

#[test]
#[cfg(opus_encode)]
#[cfg_attr(miri, ignore)]
fn cook_twice_identical() {
    // Two projects, so the second cook shares no cache with the first.
    let cook = |name: &str| {
        let project = Project::new(name);
        project.write("music/theme.wav", &tone_wav(48_000 * 3, 44_100, 2, false));
        // The same ids in both projects, so only the cook could make the bytes differ.
        audio_meta_with_id(
            &project,
            "music/theme.wav",
            Some(AssetId(0x0190_0000_0000_7000_8000_0000_0000_0001)),
            &[
                ("category", text("music")),
                (
                    "loop_start",
                    euc_reflect::settings::SettingValue::Int(22_050),
                ),
            ],
        );
        project.write("sounds/click.wav", &tone_wav(2_000, 48_000, 1, false));
        audio_meta_with_id(
            &project,
            "sounds/click.wav",
            Some(AssetId(0x0190_0000_0000_7000_8000_0000_0000_0002)),
            &[],
        );
        let out = project.0.join("out");
        let report = project
            .cooker()
            .cook(
                &mut project.db(),
                &CookTarget::editor(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        assert!(report.errors().is_empty(), "{:?}", report.errors());
        let manifest =
            std::fs::read_to_string(out.join("editor").join(crate::COOK_MANIFEST_FILE)).unwrap();
        assert!(manifest.contains(crate::audio_cook::host_math_hex()));
        std::fs::read(out.join("editor").join(crate::PACKAGE_FILE)).unwrap()
    };
    assert_eq!(cook("audio-twice-a"), cook("audio-twice-b"));
}

/// A GLB with one mesh, `body`, of axis-aligned boxes from `boxes` (min, max), outward and
/// counter-clockwise.
#[cfg(mesh)]
fn boxes_glb(boxes: &[([f32; 3], [f32; 3])]) -> Vec<u8> {
    let (mut positions, mut indices): (Vec<[f32; 3]>, Vec<u16>) = (Vec::new(), Vec::new());
    for (min, max) in boxes {
        let base = positions.len() as u16;
        for i in 0..8u16 {
            positions.push([
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            ]);
        }
        for t in [
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 6],
            [5, 7, 6],
            [0, 1, 4],
            [1, 5, 4],
            [2, 6, 3],
            [3, 6, 7],
            [0, 4, 2],
            [2, 4, 6],
            [1, 3, 5],
            [3, 7, 5],
        ] {
            indices.extend(t.iter().map(|i| base + i));
        }
    }
    let mut bin: Vec<u8> = positions
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pos_len = bin.len();
    bin.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
    let idx_len = bin.len() - pos_len;
    let lo = |a: usize| positions.iter().map(|p| p[a]).fold(f32::MAX, f32::min);
    let hi = |a: usize| positions.iter().map(|p| p[a]).fold(f32::MIN, f32::max);
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{total}}}],
"bufferViews":[{{"buffer":0,"byteLength":{pos_len}}},{{"buffer":0,"byteOffset":{pos_len},"byteLength":{idx_len}}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":{count},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}},
{{"bufferView":1,"componentType":5123,"count":{icount},"type":"SCALAR"}}],
"meshes":[{{"name":"body","primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
"nodes":[{{"name":"body","mesh":0}}]}}"#,
        lo(0),
        lo(1),
        lo(2),
        hi(0),
        hi(1),
        hi(2),
        total = bin.len(),
        count = positions.len(),
        icount = indices.len(),
    );
    crate::make_glb(json.as_bytes(), &bin)
}

/// Two 1 m boxes 2 m apart: a decomposition keeps both.
#[cfg(mesh)]
fn two_boxes() -> Vec<u8> {
    boxes_glb(&[
        ([-2.0, 0.0, -0.5], [-1.0, 1.0, 0.5]),
        ([1.0, 0.0, -0.5], [2.0, 1.0, 0.5]),
    ])
}

/// Writes a scene's sidecar with these importer settings and this id (a new one, or the
/// sidecar's own when it exists).
#[cfg(mesh)]
fn scene_meta(
    project: &Project,
    path: &str,
    id: Option<AssetId>,
    settings: &[(&str, euc_reflect::settings::SettingValue)],
) {
    let (_, name, version) = crate::cook::importer_for(path).unwrap();
    let mut importer = euc_asset_db::ImporterMeta {
        name: name.into(),
        version,
        ..Default::default()
    };
    for (key, value) in settings {
        importer.settings.insert((*key).into(), value.clone());
    }
    let meta_path = project.content().join(format!("{path}.meta"));
    let id = id.unwrap_or_else(|| {
        std::fs::read_to_string(&meta_path)
            .ok()
            .map(|text| euc_asset_db::MetaFile::parse(&text, path).unwrap().id)
            .unwrap_or_else(AssetId::new_v7)
    });
    euc_asset_db::MetaFile::new(id, types::SCENE, importer)
        .write(&meta_path)
        .unwrap();
}

#[cfg(mesh)]
fn collider<'a>(report: &'a crate::CookReport, path: &str) -> &'a crate::Artifact {
    let source = report.sources.iter().find(|s| s.path == path).unwrap();
    assert!(source.error.is_none(), "{:?}", source.error);
    source
        .artifacts
        .iter()
        .find(|a| a.type_id == types::COLLIDER)
        .expect("a collider sub-asset")
}

#[cfg(import)]
fn dev_cook(project: &Project, cooker: &Cooker) -> crate::CookReport {
    cooker
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap()
}

#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn collider_cook_twice_identical() {
    let id = AssetId(0x0190_0000_0000_7000_8000_0000_0000_0042);
    let cook = |name: &str, mode: &str| {
        let project = Project::new(name);
        project.write("props/crate.glb", &two_boxes());
        scene_meta(
            &project,
            "props/crate.glb",
            Some(id),
            &[("collision", text(mode))],
        );
        let report = dev_cook(&project, &project.cooker());
        let c = collider(&report, "props/crate.glb");
        assert_eq!(c.sub_path.as_deref(), Some("collider/body"));
        assert_eq!(c.id, AssetId::derive(id, "collider/body"));
        c.bytes.clone()
    };
    for mode in ["hull", "decompose", "trimesh"] {
        let a = cook(&format!("collider-a-{mode}"), mode);
        let b = cook(&format!("collider-b-{mode}"), mode);
        assert_eq!(a, b, "{mode} cooks the same bytes twice");
        let header = euc_physics_format::read_header(&a).unwrap();
        let kind = match mode {
            "hull" => euc_physics_format::ShapeKind::Convex,
            "decompose" => euc_physics_format::ShapeKind::Compound,
            _ => euc_physics_format::ShapeKind::TriMesh,
        };
        assert_eq!(header.kind, kind);
    }
    // No collision setting, no collider.
    let project = Project::new("collider-none");
    project.write("props/crate.glb", &two_boxes());
    let report = dev_cook(&project, &project.cooker());
    assert!(report.artifacts().all(|a| a.type_id != types::COLLIDER));
}

#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn collider_hash_is_content_hash() {
    let project = Project::new("collider-hash");
    project.write("props/crate.glb", &two_boxes());
    scene_meta(
        &project,
        "props/crate.glb",
        None,
        &[("collision", text("hull"))],
    );
    let report = dev_cook(&project, &project.cooker());
    let c = collider(&report, "props/crate.glb");
    assert_eq!(c.hash, ContentHash::of(&c.bytes));
    // The cooker's own hash of the file is the same content hash.
    let scene = crate::import_gltf_scene("props/crate.glb", &two_boxes(), &mut |_| {
        Err(AssetError::Gltf("no files".into()))
    })
    .unwrap();
    let mesh = &scene.meshes[0];
    let direct = euc_physics_cook::cook_convex(
        &euc_physics_cook::MeshInput {
            positions: &mesh.positions,
            triangles: mesh.indices.as_chunks::<3>().0,
            materials: None,
        },
        &euc_physics_cook::ConvexMode::Hull,
        &euc_physics_cook::CookBudgets::default(),
    )
    .unwrap();
    assert_eq!(direct.bytes, c.bytes);
    assert_eq!(ContentHash(direct.hash), c.hash);
}

#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn collider_key_tracks_settings_and_host_math() {
    use crate::collider_cook::{
        collider_host_math_hex, collider_key, ColliderAssetSettings, ColliderCookSettings,
        CollisionMode,
    };
    let project = Project::new("collider-key");
    project.write("props/crate.glb", &two_boxes());
    scene_meta(
        &project,
        "props/crate.glb",
        None,
        &[("collision", text("decompose"))],
    );
    let mut cooker = project.cooker();
    let first = dev_cook(&project, &cooker);
    assert_eq!(first.host_math_collider, collider_host_math_hex());
    let again = dev_cook(&project, &cooker);
    assert_eq!(again.ddc.misses, 0, "unchanged settings hit the cache");
    // The project's decomposition settings are part of the key.
    cooker.set_collider_settings(ColliderCookSettings {
        vhacd_concavity: 0.02,
        ..ColliderCookSettings::default()
    });
    assert_eq!(
        dev_cook(&project, &cooker).ddc.misses,
        1,
        "new settings miss"
    );
    // So is the asset's own part count.
    scene_meta(
        &project,
        "props/crate.glb",
        None,
        &[
            ("collision", text("decompose")),
            ("max_hulls", euc_reflect::settings::SettingValue::Int(4)),
        ],
    );
    assert_eq!(
        dev_cook(&project, &cooker).ddc.misses,
        1,
        "a new part count misses"
    );

    // Host maths keys hull and decompose, not triangle meshes.
    let project_settings = ColliderCookSettings::default();
    let key = |mode| {
        collider_key(
            &ColliderAssetSettings {
                mode,
                max_hulls: None,
            },
            &project_settings,
        )
    };
    let math = collider_host_math_hex();
    assert!(key(CollisionMode::Hull).contains(math));
    assert!(key(CollisionMode::Decompose).contains(math));
    assert!(!key(CollisionMode::TriMesh).contains(math));
    assert!(key(CollisionMode::None).is_empty());
    let fingerprint: String =
        euc_physics_cook::cook_fingerprint(euc_physics_format::ShapeKind::TriMesh)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
    assert!(key(CollisionMode::TriMesh).contains(&fingerprint));
}

#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn collider_budget_failure_names_rule() {
    let project = Project::new("collider-budget");
    project.write("props/crate.glb", &two_boxes());
    // More parts than the project's physics.cook_max_hulls allows.
    scene_meta(
        &project,
        "props/crate.glb",
        None,
        &[
            ("collision", text("decompose")),
            ("max_hulls", euc_reflect::settings::SettingValue::Int(64)),
        ],
    );
    let report = dev_cook(&project, &project.cooker());
    let errors = report.errors();
    assert!(
        errors
            .iter()
            .any(|e| e.contains("collider body") && e.contains("max_hulls")),
        "{errors:?}"
    );
    // A bad mode is refused too.
    scene_meta(
        &project,
        "props/crate.glb",
        None,
        &[("collision", text("sphere"))],
    );
    let errors = dev_cook(&project, &project.cooker()).errors();
    assert!(errors.iter().any(|e| e.contains("collision")), "{errors:?}");
}

/// APIPE-26: `write_release` feeds `build_id_fields` whether the report holds a cooked collider.
/// A release cook of the same mesh with and without a collider gives build ids that are each the
/// hash of `build_id_fields(level, colliders)` and the artifacts, so they differ only by the
/// collider fingerprint (and the collider artifact itself); a wiring that passed `false`, or
/// `true` always, fails here.
#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn release_build_ids_differ_only_by_the_collider_fingerprint() {
    use euc_io::package::PackageReader;
    let level = 3;
    // The build id as `write_release` makes it, with the collider fields on or off.
    let expected = |report: &crate::CookReport, colliders: bool| {
        let mut build = ContentHash::hasher();
        for field in crate::cook::build_id_fields(level, colliders) {
            build.field(&field);
        }
        // Every release package carries block leaves (IO-25), and its id names them.
        build.field(b"block leaves");
        for artifact in report.artifacts() {
            build.field(&artifact.hash.0);
            build.field(&artifact.id.to_bytes());
            build.field(artifact.type_id.as_bytes());
        }
        u128::from_le_bytes(build.finish().0[..16].try_into().unwrap())
    };
    let cook = |name: &str, collision: Option<&str>| {
        let project = Project::new(name);
        project.write("props/crate.glb", &two_boxes());
        let settings: Vec<_> = collision
            .map(|mode| ("collision", text(mode)))
            .into_iter()
            .collect();
        scene_meta(
            &project,
            "props/crate.glb",
            Some(AssetId(0x0190_0000_0000_7000_8000_0000_0000_0043)),
            &settings,
        );
        let mut cooker = project.cooker();
        cooker.set_zstd_level(level);
        let out = project.0.join("ship");
        let target = CookTarget::pc_client();
        let mut db = project.db();
        cooker
            .cook(&mut db, &target, CookMode::Development, None)
            .unwrap();
        license_everything(&mut db, &project.content());
        let report = cooker
            .cook(&mut db, &target, CookMode::Release, Some(&out))
            .unwrap();
        let package = report
            .package
            .clone()
            .expect("a release cook writes a package");
        let build_id = PackageReader::open(&package, VerifyMode::Always)
            .unwrap()
            .header()
            .build_id;
        (report, build_id)
    };
    let (with, with_id) = cook("release-collider", Some("hull"));
    let (without, without_id) = cook("release-no-collider", None);
    assert!(with.artifacts().any(|a| a.type_id == types::COLLIDER));
    assert!(without.artifacts().all(|a| a.type_id != types::COLLIDER));
    // Each id is its artifacts under the fields its collider count calls for, and not the other.
    assert_eq!(with_id, expected(&with, true));
    assert_ne!(
        with_id,
        expected(&with, false),
        "the collider fingerprint is in the id"
    );
    assert_eq!(without_id, expected(&without, false));
    assert_ne!(
        without_id,
        expected(&without, true),
        "no collider, no fingerprint"
    );
    // The two field lists differ by exactly the collider format and cooker.
    let mut fields = crate::cook::build_id_fields(level, false);
    fields.push(euc_physics_format::FORMAT_VERSION.to_le_bytes().to_vec());
    fields.push(euc_physics_cook::fingerprint().to_vec());
    assert_eq!(fields, crate::cook::build_id_fields(level, true));
    // Every artifact but the collider is the same in both cooks.
    let others = |report: &crate::CookReport| {
        report
            .artifacts()
            .filter(|a| a.type_id != types::COLLIDER)
            .map(|a| (a.id, a.hash))
            .collect::<Vec<_>>()
    };
    assert_eq!(others(&with), others(&without));
}

#[cfg(mesh)]
#[test]
fn build_id_names_collider_cooker() {
    let fields = crate::cook::build_id_fields(3, true);
    assert!(fields.contains(&euc_physics_format::FORMAT_VERSION.to_le_bytes().to_vec()));
    assert!(fields.contains(&euc_physics_cook::fingerprint().to_vec()));
    // Host maths never enters the build id.
    let math = euc_physics_cook::host_math_fingerprint().to_vec();
    assert!(!fields.contains(&math));
}

/// Content with no colliders gets the same build id fields with and without `mesh`: none of
/// them comes from the collider format or cooker, and none depends on the feature. Runs in both
/// builds (the `no_mesh` filter of the pre-merge step picks it up).
#[test]
fn no_mesh_and_mesh_builds_agree_on_build_ids_without_colliders() {
    let fields = crate::cook::build_id_fields(3, false);
    let expected = vec![
        euc_io::package::VERSION.to_le_bytes().to_vec(),
        euc_io::package::codec_fingerprint().to_le_bytes().to_vec(),
        vec![3],
        euc_audio_codec::FINGERPRINT.as_bytes().to_vec(),
    ];
    assert_eq!(fields, expected);
}

/// 16x16 RGBA8 in which every channel takes every byte value once.
fn every_byte_image() -> Vec<u8> {
    (0..=255u8)
        .flat_map(|i| {
            [
                i,
                255 - i,
                i.wrapping_mul(7),
                i.wrapping_mul(13).wrapping_add(5),
            ]
        })
        .collect()
}

/// Marks `path` a data image with the importer setting `usage: "data"`.
#[cfg(import)]
fn mark_data_image(project: &Project, path: &str) {
    mark_usage(project, path, "data");
}

/// Writes `path`'s `.meta` with the importer setting `usage`.
fn mark_usage(project: &Project, path: &str, usage: &str) {
    let name = match Path::new(path).extension().and_then(|e| e.to_str()) {
        Some("exr") => "exr",
        Some("jpg") => "jpeg",
        Some("ktx2") => "ktx2",
        _ => "png",
    };
    let mut importer = euc_asset_db::ImporterMeta {
        name: name.into(),
        version: 1,
        ..Default::default()
    };
    importer.settings.insert("usage".into(), text(usage));
    let meta = euc_asset_db::MetaFile::new(AssetId::new_v7(), types::TEXTURE, importer);
    meta.write(&project.content().join(format!("{path}.meta")))
        .unwrap();
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn data_image_survives_a_block_cook() {
    let project = Project::new("data-image-block");
    let texels = every_byte_image();
    project.write("maps/cells.png", &encode_png(16, 16, &texels).unwrap());
    mark_data_image(&project, "maps/cells.png");
    let target = CookTarget::pc_client();
    assert_eq!(target.compression, crate::Compression::Block);
    let report = project
        .cooker()
        .cook(&mut project.db(), &target, CookMode::Playtest, None)
        .unwrap();
    let cooked = CookedTexture::decode(&artifact(&report, "maps/cells.png").bytes).unwrap();
    assert_eq!(cooked.format, TextureFormat::Rgba8);
    assert_eq!(cooked.usage, crate::TextureUsage::Data);
    assert_eq!(cooked.mips, [texels]);
}

#[test]
fn data_image_has_one_level() {
    let texels = every_byte_image();
    let texture = crate::TextureIr {
        name: "cells".into(),
        width: 16,
        height: 16,
        pixels: crate::Pixels::Rgba8(texels.clone()),
        srgb: false,
    };
    for compression in [crate::Compression::Uncompressed, crate::Compression::Block] {
        for mips in [false, true] {
            let cooked =
                crate::cook_texture(&texture, crate::TextureUsage::Data, compression, mips)
                    .unwrap();
            assert_eq!(cooked.format, TextureFormat::Rgba8);
            assert_eq!(
                cooked.mips,
                std::slice::from_ref(&texels),
                "{compression:?} mips {mips}"
            );
            let back = CookedTexture::decode(&cooked.encode()).unwrap();
            assert_eq!(back, cooked);
        }
    }
}

#[cfg(import)]
#[test]
fn content_texture_reads_data_exactly() {
    use crate::content::{Content, ContentSource};
    let project = Project::new("data-image-content");
    let texels = every_byte_image();
    project.write("maps/cells.png", &encode_png(16, 16, &texels).unwrap());
    mark_data_image(&project, "maps/cells.png");
    // A grey PNG expands exactly: each value copied into R, G and B, alpha opaque.
    let grey: Vec<u8> = (0..=255u8).collect();
    let mut grey_png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut grey_png),
        &grey,
        16,
        16,
        image::ExtendedColorType::L8,
    )
    .unwrap();
    project.write("maps/grey.png", &grey_png);
    mark_data_image(&project, "maps/grey.png");
    let grey_rgba: Vec<u8> = grey.iter().flat_map(|&v| [v, v, v, 255]).collect();

    let out = project.0.join("out");
    project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("pc-client"))).unwrap();
    for content in [&folder, &package] {
        for (path, expected) in [("maps/cells.png", &texels), ("maps/grey.png", &grey_rgba)] {
            let texture = content.texture(path).unwrap();
            assert!(!texture.srgb, "{path}");
            assert_eq!((texture.width, texture.height), (16, 16));
            assert_eq!(
                texture.pixels,
                crate::Pixels::Rgba8(expected.clone()),
                "{path}"
            );
        }
    }
}

#[cfg(import)]
#[test]
fn lossy_or_wide_data_sources_are_refused() {
    let texels = every_byte_image();
    let exr = crate::encode_exr(2, 2, &[0.5; 16], true).unwrap();
    let jpeg = crate::encode_jpeg(16, 16, &texels, 100).unwrap();
    let wide: Vec<u16> = texels.iter().map(|&v| u16::from(v) * 257).collect();
    let mut png16 = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png16),
        ne_bytes(&wide).as_slice(),
        16,
        16,
        image::ExtendedColorType::Rgba16,
    )
    .unwrap();
    // KTX2 is refused whatever it holds: block-compressed levels, or RGBA8.
    let texture = crate::TextureIr {
        name: "cells".into(),
        width: 16,
        height: 16,
        pixels: crate::Pixels::Rgba8(texels.clone()),
        srgb: false,
    };
    let ktx2_of = |compression| {
        let cooked =
            crate::cook_texture(&texture, crate::TextureUsage::Linear, compression, false).unwrap();
        crate::encode_ktx2(&cooked).unwrap()
    };
    let ktx2_bc7 = ktx2_of(crate::Compression::Block);
    let ktx2_rgba8 = ktx2_of(crate::Compression::Uncompressed);
    // A 2-bit grey PNG's header: the decoder would scale its values, so it is refused from the
    // header alone (the image data after it is never read).
    let mut grey2 = encode_png(16, 16, &texels).unwrap();
    grey2[24] = 2;
    grey2[25] = 0;
    for (name, bytes, what) in [
        ("cells.exr", &exr, "HDR"),
        ("cells.jpg", &jpeg, "JPEG"),
        ("cells.png", &png16, "16-bit"),
        ("cells_bc7.ktx2", &ktx2_bc7, "KTX2"),
        ("cells_rgba8.ktx2", &ktx2_rgba8, "KTX2"),
    ] {
        let err = crate::decode_data_texture(bytes).unwrap_err().to_string();
        assert!(err.contains(what), "{name}: {err}");
        // The cook refuses it too, naming the reason.
        let project = Project::new(&format!("data-refused-{name}"));
        let path = format!("maps/{name}");
        project.write(&path, bytes);
        mark_data_image(&project, &path);
        let result = project.cooker().cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Playtest,
            None,
        );
        let message = match result {
            Err(err) => err.to_string(),
            Ok(report) => report
                .sources
                .iter()
                .filter_map(|s| s.error.clone())
                .collect::<Vec<_>>()
                .join("; "),
        };
        assert!(message.contains(what), "{name}: {message}");
    }
    let err = crate::decode_data_texture(&grey2).unwrap_err().to_string();
    assert!(err.contains("below 8 bits"), "{err}");
    // An 8-bit PNG is accepted.
    assert!(crate::decode_data_texture(&encode_png(16, 16, &texels).unwrap()).is_ok());

    // A folder read refuses a data JPEG too, rather than decoding it.
    use crate::content::{Content, ContentSource};
    let project = Project::new("data-refused-folder");
    project.write("maps/cells.jpg", &jpeg);
    mark_data_image(&project, "maps/cells.jpg");
    let mut folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    folder.set_placeholders(false);
    let err = folder.texture("maps/cells.jpg").unwrap_err().to_string();
    assert!(err.contains("JPEG"), "{err}");
}

/// Native-endian bytes of 16-bit samples, as the PNG encoder takes them.
#[cfg(import)]
fn ne_bytes(samples: &[u16]) -> Vec<u8> {
    samples.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

/// A cooker for `project` with `cook.color_images` set.
#[cfg(import)]
fn cooker_with(project: &Project, color_images: crate::ColorImages) -> Cooker {
    let settings = PipelineSettings {
        local_parallelism: 2,
        hot_reload_debounce_ms: 0,
        ddc_local_max_gb: 1,
        color_images,
        ..PipelineSettings::default()
    };
    Cooker::with_settings(&project.0, &project.content(), settings).unwrap()
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn pixel_image_survives_a_block_cook() {
    let project = Project::new("pixel-image-block");
    let texels = every_byte_image();
    project.write("sprites/hero.png", &encode_png(16, 16, &texels).unwrap());
    mark_usage(&project, "sprites/hero.png", "pixel");
    for target in [CookTarget::pc_client(), CookTarget::editor()] {
        let report = project
            .cooker()
            .cook(&mut project.db(), &target, CookMode::Playtest, None)
            .unwrap();
        let cooked = CookedTexture::decode(&artifact(&report, "sprites/hero.png").bytes).unwrap();
        assert_eq!(cooked.format, TextureFormat::Rgba8Srgb, "{}", target.name);
        assert_eq!(cooked.usage, crate::TextureUsage::Pixel);
        assert_eq!(
            cooked.mips,
            std::slice::from_ref(&texels),
            "{}",
            target.name
        );
        let ir = crate::content::texture_ir(&cooked).unwrap();
        assert!(ir.srgb);
        assert_eq!(ir.pixels, crate::Pixels::Rgba8(texels.clone()));
    }
    // One level and exact texels whatever the target asks for.
    let texture = crate::TextureIr {
        name: "hero".into(),
        width: 16,
        height: 16,
        pixels: crate::Pixels::Rgba8(texels.clone()),
        srgb: true,
    };
    for compression in [crate::Compression::Uncompressed, crate::Compression::Block] {
        for mips in [false, true] {
            let cooked =
                crate::cook_texture(&texture, crate::TextureUsage::Pixel, compression, mips)
                    .unwrap();
            assert_eq!(cooked.format, TextureFormat::Rgba8Srgb);
            assert_eq!(cooked.mips, std::slice::from_ref(&texels));
        }
    }
}

#[cfg(mesh)]
#[test]
fn exact_projects_cook_colour_images_exactly() {
    let project = Project::new("pixel-exact-project");
    let texels = every_byte_image();
    let png = encode_png(16, 16, &texels).unwrap();
    project.write("sprites/hero.png", &png);
    project.write("sprites/walk_n.png", &png);
    project.write("props/crate.png", &png);
    mark_usage(&project, "props/crate.png", "color");
    project.write(
        "sky/glow.exr",
        &crate::encode_exr(2, 2, &[0.5; 16], true).unwrap(),
    );
    // A prop whose material samples an external image beside it.
    let prop = gltf_with_missing_image().replace("gone.png", "skin.png");
    project.write("props/tri.gltf", prop.as_bytes());
    project.write("props/tri.bin", &tri_bin(1.0));
    project.write("props/skin.png", &png);
    let texture = crate::TextureIr {
        name: "bricks".into(),
        width: 16,
        height: 16,
        pixels: crate::Pixels::Rgba8(texels.clone()),
        srgb: true,
    };
    let bc7 = crate::cook_texture(
        &texture,
        crate::TextureUsage::Color,
        crate::Compression::Block,
        false,
    )
    .unwrap();
    project.write("props/bricks.ktx2", &crate::encode_ktx2(&bc7).unwrap());
    let cook = |color_images| {
        cooker_with(&project, color_images)
            .cook(
                &mut project.db(),
                &CookTarget::pc_client(),
                CookMode::Playtest,
                None,
            )
            .unwrap()
    };
    let report = cook(crate::ColorImages::Exact);
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let cooked = |path: &str| CookedTexture::decode(&artifact(&report, path).bytes).unwrap();
    let hero = cooked("sprites/hero.png");
    assert_eq!(
        (hero.format, hero.usage, hero.mips.len()),
        (TextureFormat::Rgba8Srgb, crate::TextureUsage::Pixel, 1)
    );
    assert_eq!(hero.mips[0], texels);
    // The name rule still wins, with a warning naming the override.
    assert_eq!(cooked("sprites/walk_n.png").format, TextureFormat::Bc5);
    let walk = report
        .sources
        .iter()
        .find(|s| s.path == "sprites/walk_n.png")
        .unwrap();
    assert!(
        walk.warnings
            .iter()
            .any(|w| w.contains("sprites/walk_n.png") && w.contains("usage: \"pixel\"")),
        "{:?}",
        walk.warnings
    );
    // An explicit colour image, an EXR and a KTX2 keep their usual cooks.
    assert_eq!(cooked("props/crate.png").format, TextureFormat::Bc7Srgb);
    assert_eq!(cooked("sky/glow.exr").usage, crate::TextureUsage::Linear);
    assert_eq!(cooked("props/bricks.ktx2").mips, bc7.mips);
    // An external image a scene names is a standalone image, so it follows the setting.
    assert_eq!(cooked("props/skin.png").usage, crate::TextureUsage::Pixel);
    // The warning comes back from the cache too.
    let again = cook(crate::ColorImages::Exact);
    assert_eq!(again.ddc.misses, 0);
    let walk = again
        .sources
        .iter()
        .find(|s| s.path == "sprites/walk_n.png")
        .unwrap();
    assert!(!walk.warnings.is_empty());

    let filtered = cook(crate::ColorImages::Filtered);
    let hero = CookedTexture::decode(&artifact(&filtered, "sprites/hero.png").bytes).unwrap();
    assert_eq!(hero.format, TextureFormat::Bc7Srgb);
    let walk = filtered
        .sources
        .iter()
        .find(|s| s.path == "sprites/walk_n.png")
        .unwrap();
    assert!(walk.warnings.is_empty(), "{:?}", walk.warnings);
}

#[cfg(mesh)]
#[test]
fn color_images_leaves_filtered_keys_alone() {
    let project = Project::new("pixel-keys");
    fill(&project);
    let bricks = crate::TextureIr {
        name: "bricks".into(),
        width: 4,
        height: 4,
        pixels: crate::Pixels::Rgba8(vec![90; 64]),
        srgb: true,
    };
    let cooked = crate::cook_texture(
        &bricks,
        crate::TextureUsage::Color,
        crate::Compression::Uncompressed,
        false,
    )
    .unwrap();
    project.write(
        "textures/bricks.ktx2",
        &crate::encode_ktx2(&cooked).unwrap(),
    );
    let cook = |color_images| {
        cooker_with(&project, color_images)
            .cook(
                &mut project.db(),
                &CookTarget::editor(),
                CookMode::Development,
                None,
            )
            .unwrap()
    };
    let first = cook(crate::ColorImages::Filtered);
    assert!(first.ddc.misses > 0);
    // A project with no config reads as filtered: the same keys.
    let default = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert_eq!(default.ddc.misses, 0);
    // Exact changes the keys of the plain colour image, which cooks as pixel, and of the
    // name-rule normal map, whose cook now warns; the scenes, the sound and a KTX2 (which keeps
    // its own levels) keep theirs.
    let exact = cook(crate::ColorImages::Exact);
    assert_eq!(exact.ddc.misses, 2);
    let wall = CookedTexture::decode(&artifact(&exact, "textures/wall.png").bytes).unwrap();
    assert_eq!(wall.usage, crate::TextureUsage::Pixel);
    assert_eq!(cook(crate::ColorImages::Filtered).ddc.misses, 0);
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn pixel_folder_and_package_reads_match() {
    use crate::content::{Content, ContentSource};
    let project = Project::new("pixel-folder-package");
    let texels = every_byte_image();
    let png = encode_png(16, 16, &texels).unwrap();
    project.write("sprites/marked.png", &png);
    mark_usage(&project, "sprites/marked.png", "pixel");
    project.write("sprites/plain.png", &png);
    let out = project.0.join("out");
    cooker_with(&project, crate::ColorImages::Exact)
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("pc-client"))).unwrap();
    for path in ["sprites/marked.png", "sprites/plain.png"] {
        let (a, b) = (
            folder.texture(path).unwrap(),
            package.texture(path).unwrap(),
        );
        assert!(a.srgb && b.srgb, "{path}");
        assert_eq!(a.pixels, crate::Pixels::Rgba8(texels.clone()), "{path}");
        assert_eq!(a.pixels, b.pixels, "{path}");
        let (a, b) = (
            folder.cooked_texture(path).unwrap(),
            package.cooked_texture(path).unwrap(),
        );
        assert_eq!((a.format, a.mips.len()), (b.format, b.mips.len()), "{path}");
        assert_eq!(a.mips, b.mips, "{path}");
        assert_eq!(b.usage, crate::TextureUsage::Pixel, "{path}");
    }
    // A folder read sees the name and the .meta, not the project default.
    assert_eq!(
        folder.cooked_texture("sprites/marked.png").unwrap().usage,
        crate::TextureUsage::Pixel
    );
    assert_eq!(
        folder.cooked_texture("sprites/plain.png").unwrap().usage,
        crate::TextureUsage::Color
    );
}

#[test]
fn pixel_refuses_hdr_and_ktx2() {
    use crate::content::{Content, ContentSource};
    let texels = every_byte_image();
    let texture = crate::TextureIr {
        name: "cells".into(),
        width: 16,
        height: 16,
        pixels: crate::Pixels::Rgba8(texels),
        srgb: true,
    };
    let ktx2 = crate::encode_ktx2(
        &crate::cook_texture(
            &texture,
            crate::TextureUsage::Color,
            crate::Compression::Uncompressed,
            false,
        )
        .unwrap(),
    )
    .unwrap();
    #[cfg_attr(not(import), allow(unused_mut))]
    let mut cases = vec![("bricks.ktx2", ktx2, "KTX2")];
    // Writing the EXR needs the source importers; refusing it, like the KTX2, does not (APIPE-41).
    #[cfg(import)]
    cases.push((
        "glow.exr",
        crate::encode_exr(2, 2, &[0.5; 16], true).unwrap(),
        "HDR",
    ));
    for (name, bytes, what) in &cases {
        let err = crate::decode_pixel_texture(bytes).unwrap_err().to_string();
        assert!(
            err.contains("pixel image") && err.contains(what),
            "{name}: {err}"
        );
        let project = Project::new(&format!("pixel-refused-{name}"));
        let path = format!("sprites/{name}");
        project.write(&path, bytes);
        mark_usage(&project, &path, "pixel");
        let result = project.cooker().cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Playtest,
            None,
        );
        let message = match result {
            Err(err) => err.to_string(),
            Ok(report) => report
                .sources
                .iter()
                .filter_map(|s| s.error.clone())
                .collect::<Vec<_>>()
                .join("; "),
        };
        assert!(message.contains("pixel image"), "{name}: {message}");
        let mut folder = Content::open(ContentSource::Folder(project.content())).unwrap();
        folder.set_placeholders(false);
        let err = folder.cooked_texture(&path).unwrap_err().to_string();
        assert!(err.contains("pixel image"), "{name}: {err}");
    }
}

#[test]
fn color_images_setting_reads() {
    use euc_reflect::settings::Values;
    for (text, expected) in [
        ("exact", crate::ColorImages::Exact),
        ("filtered", crate::ColorImages::Filtered),
        ("nearest", crate::ColorImages::Filtered),
    ] {
        let values = Values::from_ron(&format!(r#"{{"cook.color_images": "{text}"}}"#)).unwrap();
        assert_eq!(
            PipelineSettings::from_values(&values).color_images,
            expected
        );
    }
}

#[test]
fn bc7_quality_setting_reads() {
    use euc_reflect::settings::Values;
    assert_eq!(
        PipelineSettings::default().bc7_quality,
        crate::Bc7Quality::Balanced
    );
    for (text, expected) in [
        ("fast", crate::Bc7Quality::Fast),
        ("balanced", crate::Bc7Quality::Balanced),
        ("thorough", crate::Bc7Quality::Thorough),
        ("best", crate::Bc7Quality::Balanced),
    ] {
        let values = Values::from_ron(&format!(r#"{{"cook.bc7_quality": "{text}"}}"#)).unwrap();
        assert_eq!(PipelineSettings::from_values(&values).bc7_quality, expected);
    }
}

/// APIPE-14: `cook.bc7_quality` moves the keys of textures and scenes in a block-compressed
/// cook only, and the default leaves every key as the processor version makes it.
#[cfg(mesh)]
#[test]
fn bc7_quality_changes_texture_keys_only() {
    let project = Project::new("bc7-quality-keys");
    fill(&project);
    let cook = |quality, target: &CookTarget| {
        let settings = PipelineSettings {
            local_parallelism: 2,
            hot_reload_debounce_ms: 0,
            ddc_local_max_gb: 1,
            bc7_quality: quality,
            ..PipelineSettings::default()
        };
        Cooker::with_settings(&project.0, &project.content(), settings)
            .unwrap()
            .cook(&mut project.db(), target, CookMode::Development, None)
            .unwrap()
    };
    let client = CookTarget::pc_client();
    assert!(cook(crate::Bc7Quality::Balanced, &client).ddc.misses > 0);
    // A project with no config reads as balanced: the same keys.
    let default = project
        .cooker()
        .cook(&mut project.db(), &client, CookMode::Development, None)
        .unwrap();
    assert_eq!(default.ddc.misses, 0);
    // Fast moves the two textures and the two scenes; the sound and the data file keep theirs.
    let fast = cook(crate::Bc7Quality::Fast, &client);
    assert_eq!(fast.ddc.misses, 4);
    assert_eq!(cook(crate::Bc7Quality::Balanced, &client).ddc.misses, 0);
    // The editor target does not block-compress, so its keys ignore the setting.
    assert!(
        cook(crate::Bc7Quality::Balanced, &CookTarget::editor())
            .ddc
            .misses
            > 0
    );
    assert_eq!(
        cook(crate::Bc7Quality::Thorough, &CookTarget::editor())
            .ddc
            .misses,
        0
    );
}

/// A two-frame Aseprite sheet at `chars/hero.sheet.json` and its PNG.
#[cfg(import)]
fn write_sheet(project: &Project, grey_scale: u32) {
    use crate::sprite_sheet::tests::{aseprite, frame};
    let rgba: Vec<u8> = (0..8u32)
        .flat_map(|i| {
            let v = ((i % 4 / 2 + 1) * grey_scale) as u8;
            [v, v, v, 255]
        })
        .collect();
    project.write("chars/hero.png", &encode_png(4, 2, &rgba).unwrap());
    let doc = aseprite(
        vec![
            frame([0, 0, 2, 2], [0, 0], [2, 2], 100),
            frame([2, 0, 2, 2], [0, 0], [2, 2], 150),
        ],
        serde_json::json!({ "frameTags": [
            { "name": "idle", "from": 0, "to": 1, "direction": "pingpong", "data": "event: blink@1" }
        ] }),
    );
    project.write(
        "chars/hero.sheet.json",
        &serde_json::to_vec_pretty(&doc).unwrap(),
    );
}

#[test]
fn sheet_json_is_its_own_format() {
    use crate::AssetFormat;
    let of = |p: &str| AssetFormat::of(Path::new(p));
    assert_eq!(of("chars/a.sheet.json"), Some(AssetFormat::SpriteSheet));
    assert_eq!(of("chars/A.SHEET.JSON"), Some(AssetFormat::SpriteSheet));
    assert_eq!(of("chars/a.json"), Some(AssetFormat::Json));
    assert_eq!(of("chars/sheet.json"), Some(AssetFormat::Json));
    assert!(AssetFormat::SpriteSheet.imported() && !AssetFormat::Json.imported());
    assert_eq!(
        crate::cook::importer_for("a.sheet.json").map(|(t, _, _)| t),
        Some(types::SPRITE_SHEET)
    );
    assert_eq!(crate::cook::importer_for("a.json"), None);
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn sheet_cook_twice_identical() {
    // Two projects, so the second cook shares no cache with the first.
    let cook = |name: &str| {
        let project = Project::new(name);
        write_sheet(&project, 60);
        let report = dev_cook(&project, &project.cooker());
        assert!(report.errors().is_empty(), "{:?}", report.errors());
        artifact(&report, "chars/hero.sheet.json").bytes.clone()
    };
    let first = cook("sheet-twice-a");
    assert_eq!(first, cook("sheet-twice-b"));
    let sheet = crate::SpriteSheetIr::decode(&first).unwrap();
    // The texture is the sheet's PNG (APIPE-20).
    assert_eq!(sheet.texture_size, [4, 2]);
    assert_eq!(sheet.clips[0].events[0].name, "blink");
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn png_is_a_build_reference_of_the_sheet() {
    use crate::hot_reload::HotReload;
    use euc_io::Vfs;
    use std::time::Instant;
    let project = Project::new("sheet-edges");
    write_sheet(&project, 60);
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    let report = cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let sheet = db.by_path("chars/hero.sheet.json").unwrap();
    let png = db.by_path("chars/hero.png").unwrap();
    assert_eq!(db.get(sheet).unwrap().type_id, types::SPRITE_SHEET);
    assert_eq!(
        db.graph().edges(sheet),
        [(png, euc_asset_db::EdgeKind::Build)]
    );
    // Editing the PNG re-cooks the sheet.
    let vfs = Vfs::new();
    let mut hot = HotReload::new(&cooker, target);
    assert!(hot
        .poll(&cooker, &mut db, Some(&vfs), Instant::now())
        .unwrap()
        .is_empty());
    let before = db.get(sheet).unwrap().cooked[0].hash;
    write_sheet(&project, 70);
    let changes = hot
        .poll(&cooker, &mut db, Some(&vfs), Instant::now())
        .unwrap();
    let change = changes.iter().find(|c| c.path == "chars/hero.png").unwrap();
    assert!(change.recooked.contains(&sheet), "{changes:?}");
    assert_ne!(db.get(sheet).unwrap().cooked[0].hash, before);
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn content_sprite_sheet_folder_matches_package() {
    use crate::content::{Content, ContentSource};
    let project = Project::new("sheet-content");
    write_sheet(&project, 60);
    let out = project.0.join("out");
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("editor"))).unwrap();
    let loose = folder.sprite_sheet("chars/hero.sheet.json").unwrap();
    assert_eq!(
        package.sprite_sheet("chars/hero.sheet.json").unwrap(),
        loose
    );
    assert_eq!(loose.clips[0].mode, crate::ClipMode::PingPong);
    for content in [&folder, &package] {
        let err = content
            .read("chars/hero.sheet.json")
            .unwrap_err()
            .to_string();
        assert!(err.contains("Content::sprite_sheet"), "{err}");
    }
}

/// IO-16: a browser build reads the cook's package from memory, fetched whole. The same calls
/// load the same assets from the bytes as from the file, with the same checks.
// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn a_package_in_memory_loads_what_its_file_does() {
    use crate::content::{Content, ContentSource};
    let project = Project::new("memory-content");
    write_sheet(&project, 60);
    let texels: Vec<u8> = (0..32 * 32u32)
        .flat_map(|i| [(i % 32 * 8) as u8, (i / 32 * 8) as u8, 90, 255])
        .collect();
    project.write("textures/wall.png", &encode_png(32, 32, &texels).unwrap());
    project.write("data/tuning.ron", b"(speed: 3)");
    let out = project.0.join("out");
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let file = out.join("pc-client").join(crate::PACKAGE_FILE);
    let bytes: std::sync::Arc<[u8]> = std::fs::read(&file).unwrap().into();
    let on_disk = Content::open(ContentSource::Package(file)).unwrap();
    let source = ContentSource::Memory(bytes.clone());
    assert!(source.is_package());
    assert_eq!(source.path(), Path::new(crate::PACKAGE_FILE));
    assert_eq!(
        format!("{source:?}"),
        format!("Memory({} bytes)", bytes.len())
    );
    let memory = Content::open(source.clone()).unwrap();
    assert_eq!(memory.source(), Some(&source));
    assert!(memory.is_cooked() && !memory.placeholders());

    for path in [
        "textures/wall.png",
        "chars/hero.sheet.json",
        "data/tuning.ron",
    ] {
        assert!(memory.exists(path), "{path}");
    }
    assert!(!memory.exists("chars/hero.png.meta") && !memory.exists("missing.ron"));
    assert_eq!(
        memory.texture("textures/wall.png").unwrap(),
        on_disk.texture("textures/wall.png").unwrap()
    );
    assert_eq!(
        memory.cooked_texture("textures/wall.png").unwrap(),
        on_disk.cooked_texture("textures/wall.png").unwrap()
    );
    assert_eq!(
        memory.sprite_sheet("chars/hero.sheet.json").unwrap(),
        on_disk.sprite_sheet("chars/hero.sheet.json").unwrap()
    );
    assert_eq!(memory.read("data/tuning.ron").unwrap(), b"(speed: 3)");
    // A missing asset is an error naming the package, never a placeholder.
    let err = memory
        .texture("textures/missing.png")
        .unwrap_err()
        .to_string();
    assert!(err.contains(crate::PACKAGE_FILE), "{err}");
    assert!(memory.placeholders_served().is_empty());

    // Bytes that are not a package do not open.
    let err = Content::open(ContentSource::Memory(b"<!doctype html>".to_vec().into()))
        .err()
        .unwrap();
    assert!(err.to_string().contains(crate::PACKAGE_FILE), "{err}");
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn plain_json_stays_a_plain_file() {
    use crate::content::{Content, ContentSource};
    let project = Project::new("plain-json");
    write_sheet(&project, 60);
    project.write("chars/hero.stats.json", b"{\"speed\": 3}");
    let mut db = project.db();
    db.ensure_source(
        "chars/hero.stats.json",
        types::FILE,
        euc_asset_db::ImporterMeta {
            name: "file".into(),
            version: 1,
            ..Default::default()
        },
    )
    .unwrap();
    let out = project.0.join("out");
    let report = project
        .cooker()
        .cook(
            &mut db,
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    assert_eq!(
        db.get(db.by_path("chars/hero.stats.json").unwrap())
            .unwrap()
            .type_id,
        types::FILE
    );
    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("editor"))).unwrap();
    for content in [&folder, &package] {
        assert_eq!(
            content.text("chars/hero.stats.json").unwrap(),
            "{\"speed\": 3}"
        );
    }
}

/// The keys a cook gives a PNG and a sprite sheet with fixed ids, against their values before
/// APIPE-20 (`main` at `2fb919a4`): sheets key on their own `sprite-sheet` input, so the PNG's
/// key, like every other non-sheet key, is unchanged, and the sheet's changes.
// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn a_png_key_is_pinned_and_sheets_key_on_their_own_input() {
    let project = Project::new("pinned-key");
    write_sheet(&project, 60);
    let cooker = project.cooker();
    dev_cook(&project, &cooker);
    for (path, id) in [
        (
            "chars/hero.png",
            0x0190_0000_0000_7000_8000_0000_0000_0001u128,
        ),
        (
            "chars/hero.sheet.json",
            0x0190_0000_0000_7000_8000_0000_0000_0002,
        ),
    ] {
        let meta_path = project.content().join(format!("{path}.meta"));
        let text = std::fs::read_to_string(&meta_path).unwrap();
        let mut meta = euc_asset_db::MetaFile::parse(&text, path).unwrap();
        meta.id = AssetId(id);
        meta.write(&meta_path).unwrap();
    }
    let db = project.db();
    let target = CookTarget::editor();
    let png = cooker.source_key_hex(&db, &target, "chars/hero.png");
    let sheet = cooker.source_key_hex(&db, &target, "chars/hero.sheet.json");
    // Re-pinned with TEXTURE_PROCESSOR_VERSION 7 (APIPE-51) and GLTF_IMPORTER_VERSION 4
    // (APIPE-56): every source keys on both.
    assert_eq!(
        png,
        "e75a5df93d0bae86de49f9b0b01b21fa39bac53b1b156a8422590648211bd231"
    );
    assert_ne!(
        sheet,
        "3ddbff73a0afb637405c61c962215f0c722214b2dacf065b17681e22ac82e662"
    );
}

/// An Aseprite export with trimmed frames, a merged duplicate, two directions, a ping-pong
/// with `repeat` and an event, at `chars/hero.sheet.json`, and its PNG with every texel
/// distinct. Returns the export's sheet.
#[cfg(import)]
fn write_rich_sheet(project: &Project) -> crate::SpriteSheetIr {
    use crate::sprite_sheet::tests::{aseprite, frame};
    let rgba: Vec<u8> = (0..8 * 4u32)
        .flat_map(|i| [(i % 8 * 30) as u8, (i / 8 * 60) as u8, 9, 255])
        .collect();
    let png = encode_png(8, 4, &rgba).unwrap();
    project.write("chars/hero.png", &png);
    let mut hop = serde_json::json!({ "name": "hop/0", "from": 0, "to": 1, "direction": "pingpong",
        "repeat": "2", "data": "event: land@1" });
    let doc = aseprite(
        vec![
            frame([0, 0, 4, 4], [0, 0], [4, 4], 100),
            frame([4, 0, 2, 3], [1, 1], [4, 4], 120),
            frame([0, 0, 4, 4], [0, 0], [4, 4], 100),
            frame([6, 0, 2, 2], [2, 2], [4, 4], 120),
        ],
        // A hurt box on every frame, and a muzzle point on frame 1 alone (hidden from frame 2),
        // so the merged duplicate (frames 0 and 2) keeps its one table frame.
        serde_json::json!({ "frameTags": [hop.take(), {
            "name": "hop/1", "from": 2, "to": 3, "direction": "pingpong", "repeat": "2"
        }], "slices": [
            { "name": "hurt", "keys": [{ "frame": 0, "bounds": { "x": 1, "y": 0, "w": 2, "h": 4 } }] },
            { "name": "muzzle", "keys": [
                { "frame": 1, "bounds": { "x": 3, "y": 1, "w": 1, "h": 1 }, "pivot": { "x": 0, "y": 0 } },
                { "frame": 2, "bounds": { "x": 0, "y": 0, "w": 0, "h": 0 } }
            ] }
        ] }),
    );
    let json = serde_json::to_vec_pretty(&doc).unwrap();
    project.write("chars/hero.sheet.json", &json);
    crate::import_sprite_sheet("chars/hero.sheet.json", &json, None, &mut |_| {
        Ok(png.clone())
    })
    .unwrap()
    .0
}

/// A manifest at `chars/hero.msheet` describing what [`write_sheet`] writes.
#[cfg(import)]
fn write_msheet(project: &Project, grey_scale: u32) {
    write_sheet(project, grey_scale);
    std::fs::remove_file(project.content().join("chars/hero.sheet.json")).unwrap();
    project.write(
        "chars/hero.msheet",
        br#"(
    format: 1,
    image: "hero.png",
    layout: Grid(
        frame: (2, 2),
    ),
    clips: [
        (
            name: "idle",
            durations_ms: [100, 150],
            mode: PingPong,
            events: [(name: "blink", frame: 1)],
        ),
    ],
)
"#,
    );
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn msheet_and_aseprite_cook_the_same_record() {
    let project = Project::new("msheet-same");
    let ir = write_rich_sheet(&project);
    assert_eq!(ir.directions, 2);
    let crate::SheetLayout::Table { frames, .. } = &ir.layout else {
        panic!("a table");
    };
    // The duplicate frame was merged.
    assert_eq!(frames.len(), 3);
    // Its marks came through: a hurt box on each frame, the muzzle on table frame 1 alone.
    let names: Vec<(u32, &str)> = ir
        .marks
        .iter()
        .map(|m| (m.frame, m.name.as_str()))
        .collect();
    assert_eq!(
        names,
        [(0, "hurt"), (1, "hurt"), (1, "muzzle"), (2, "hurt")]
    );
    let manifest = crate::SheetManifest::from_ir(&ir, "hero.png");
    assert_eq!(manifest.format, 2);
    project.write("chars/hero.msheet", manifest.to_ron().as_bytes());
    let report = dev_cook(&project, &project.cooker());
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let aseprite = artifact(&report, "chars/hero.sheet.json").bytes.clone();
    let msheet = artifact(&report, "chars/hero.msheet").bytes.clone();
    assert_eq!(msheet, aseprite);
    assert_eq!(crate::SpriteSheetIr::decode(&msheet).unwrap(), ir);
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn msheet_cook_twice_identical() {
    let cook = |name: &str| {
        let project = Project::new(name);
        write_msheet(&project, 60);
        let report = dev_cook(&project, &project.cooker());
        assert!(report.errors().is_empty(), "{:?}", report.errors());
        artifact(&report, "chars/hero.msheet").bytes.clone()
    };
    let first = cook("msheet-twice-a");
    assert_eq!(first, cook("msheet-twice-b"));
    let sheet = crate::SpriteSheetIr::decode(&first).unwrap();
    assert_eq!(sheet.texture_size, [4, 2]);
    assert_eq!(sheet.clips[0].events[0].name, "blink");
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn msheet_png_is_a_build_reference() {
    use crate::hot_reload::HotReload;
    use euc_io::Vfs;
    use std::time::Instant;
    let project = Project::new("msheet-edges");
    write_msheet(&project, 60);
    let cooker = project.cooker();
    let mut db = project.db();
    let target = CookTarget::editor();
    let report = cooker
        .cook(&mut db, &target, CookMode::Development, None)
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let sheet = db.by_path("chars/hero.msheet").unwrap();
    let png = db.by_path("chars/hero.png").unwrap();
    assert_eq!(db.get(sheet).unwrap().type_id, types::SPRITE_SHEET);
    assert_eq!(
        db.get(sheet).unwrap().importer.as_ref().unwrap().name,
        "msheet"
    );
    assert_eq!(
        db.graph().edges(sheet),
        [(png, euc_asset_db::EdgeKind::Build)]
    );
    let vfs = Vfs::new();
    let mut hot = HotReload::new(&cooker, target);
    assert!(hot
        .poll(&cooker, &mut db, Some(&vfs), Instant::now())
        .unwrap()
        .is_empty());
    let before = db.get(sheet).unwrap().cooked[0].hash;
    write_sheet(&project, 70);
    let changes = hot
        .poll(&cooker, &mut db, Some(&vfs), Instant::now())
        .unwrap();
    let change = changes.iter().find(|c| c.path == "chars/hero.png").unwrap();
    assert!(change.recooked.contains(&sheet), "{changes:?}");
    assert_ne!(db.get(sheet).unwrap().cooked[0].hash, before);
}

/// An `.msheet` keys on its own `msheet` input as well as the sheets' `sprite-sheet` one; an
/// Aseprite sheet's key is the one it had before APIPE-18.
// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn msheet_keys_on_its_own_input() {
    let project = Project::new("msheet-key");
    write_sheet(&project, 60);
    project.write(
        "chars/hero.msheet",
        &std::fs::read(project.content().join("chars/hero.sheet.json")).unwrap(),
    );
    let cooker = project.cooker();
    // The `.msheet` holds JSON, so it fails to cook; its key does not need it to cook.
    let _ = dev_cook(&project, &cooker);
    for (path, id) in [
        (
            "chars/hero.sheet.json",
            0x0190_0000_0000_7000_8000_0000_0000_0002u128,
        ),
        (
            "chars/hero.msheet",
            0x0190_0000_0000_7000_8000_0000_0000_0003,
        ),
    ] {
        let meta_path = project.content().join(format!("{path}.meta"));
        let text = std::fs::read_to_string(&meta_path).unwrap();
        let mut meta = euc_asset_db::MetaFile::parse(&text, path).unwrap();
        meta.id = AssetId(id);
        meta.write(&meta_path).unwrap();
    }
    let db = project.db();
    let target = CookTarget::editor();
    let json = cooker.source_key_hex(&db, &target, "chars/hero.sheet.json");
    let msheet = cooker.source_key_hex(&db, &target, "chars/hero.msheet");
    // The key APIPE-54 moved by its sprite sheet importer version 3 (before it, from APIPE-18
    // at `178b609e`, `e76e688f…eab46`), and again with GLTF_IMPORTER_VERSION 4 (APIPE-56);
    // the `.msheet` beside it does not move it.
    assert_eq!(
        json,
        "b8912eba872ca138bf1abb7218b45df8bf152c7b715ee7f8ba8a54b1a18826f4"
    );
    assert_ne!(msheet, json);
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn content_msheet_folder_matches_package() {
    use crate::content::{Content, ContentSource};
    let project = Project::new("msheet-content");
    write_msheet(&project, 60);
    let out = project.0.join("out");
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("editor"))).unwrap();
    let loose = folder.sprite_sheet("chars/hero.msheet").unwrap();
    assert_eq!(package.sprite_sheet("chars/hero.msheet").unwrap(), loose);
    assert_eq!(loose.clips[0].mode, crate::ClipMode::PingPong);
    for content in [&folder, &package] {
        let err = content.read("chars/hero.msheet").unwrap_err().to_string();
        assert!(err.contains("Content::sprite_sheet"), "{err}");
    }
}

/// A cooker for `project` with the shared cache at `share` (APIPE-09).
#[cfg(mesh)]
fn shared_cooker(project: &Project, share: &str, write: bool) -> Result<Cooker, crate::AssetError> {
    let settings = PipelineSettings {
        local_parallelism: 2,
        ddc_local_max_gb: 1,
        ddc_shared_url: share.into(),
        ddc_shared_write: write,
        ..PipelineSettings::default()
    };
    Cooker::with_settings(&project.0, &project.content(), settings)
}

#[cfg(mesh)]
#[test]
fn shared_cache_serves_a_second_machine() {
    // Two projects stand in for two machines with the same content and their own local caches.
    let ci = Project::new("shared-ci");
    let dev = Project::new("shared-dev");
    let share = Project::new("shared-share");
    fill(&ci);
    let url = share.0.to_str().unwrap().to_string();
    let cook = |cooker: &Cooker, project: &Project| {
        cooker
            .cook(
                &mut project.db(),
                &CookTarget::pc_client(),
                CookMode::Development,
                None,
            )
            .unwrap()
    };

    // The CI machine writes: every entry it stores goes to the share.
    let first = cook(&shared_cooker(&ci, &url, true).unwrap(), &ci);
    assert!(first.errors().is_empty(), "{:?}", first.errors());
    assert!(first.ddc.puts > 0);
    assert_eq!(first.ddc.shared_puts, first.ddc.puts);
    assert_eq!(first.shared_cache, Some((url.clone(), true)));
    assert!(first.lines().iter().any(|l| l.contains("read and write")));

    // The developer machine has the same checkout: the sources and their `.meta` files, which
    // carry the asset ids the keys are built from.
    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    copy_dir(&ci.content(), &dev.content());

    // It reads: nothing cooks, every entry comes down, nothing goes up.
    let count = |dir: &Path| -> usize {
        std::fs::read_dir(dir.join("v1/entries"))
            .unwrap()
            .flatten()
            .map(|shard| std::fs::read_dir(shard.path()).unwrap().count())
            .sum()
    };
    let before = count(&share.0);
    let second = cook(&shared_cooker(&dev, &url, false).unwrap(), &dev);
    assert!(second.errors().is_empty(), "{:?}", second.errors());
    assert_eq!(second.ddc.misses, 0, "{:?}", second.ddc);
    assert_eq!(second.ddc.puts, 0);
    assert_eq!(second.ddc.shared_hits, first.ddc.puts);
    assert_eq!(second.ddc.shared_puts, 0);
    assert!(second.ddc.bytes_down > 0);
    assert_eq!(count(&share.0), before);
    assert!(second.artifacts().all(|a| a.cache_hit));
    let hashes = |report: &crate::CookReport| -> Vec<ContentHash> {
        report.artifacts().map(|a| a.hash).collect()
    };
    assert_eq!(hashes(&first), hashes(&second));

    // The entries are local now: a third cook does not touch the share.
    let third = cook(&shared_cooker(&dev, &url, false).unwrap(), &dev);
    assert_eq!((third.ddc.misses, third.ddc.shared_hits), (0, 0));
}

#[cfg(mesh)]
#[test]
fn shared_cache_write_policy() {
    let project = Project::new("shared-policy");
    fill(&project);
    let missing = project.0.join("no-such-share");
    let missing = missing.to_str().unwrap();

    // A read-only machine that cannot reach the share cooks locally and says so.
    let cooker = shared_cooker(&project, missing, false).unwrap();
    assert!(cooker.shared_cache_warning().unwrap().contains("not there"));
    let report = cooker
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap();
    assert!(report.errors().is_empty());
    assert_eq!(report.shared_cache, None);
    assert!(report
        .lines()
        .iter()
        .any(|l| l.starts_with("warning shared cache:")));
    assert!(
        !Path::new(missing).exists(),
        "a reader does not make the share"
    );

    // An address this build cannot open is the same warning for a reader, and an error for a
    // writer, as is writing with no address.
    let ftp = shared_cooker(&project, "ftp://host/ddc", false).unwrap();
    assert!(ftp.shared_cache_warning().unwrap().contains("folder"));
    assert!(shared_cooker(&project, "ftp://host/ddc", true).is_err());
    assert!(shared_cooker(&project, "", true).is_err());

    // A writer makes a missing folder share.
    shared_cooker(&project, missing, true).unwrap();
    assert!(Path::new(missing).is_dir());
}

/// The same checkout on another machine: the sources and their `.meta` files, which carry the
/// asset ids the keys are built from.
#[cfg(all(mesh, remote))]
fn copy_checkout(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_checkout(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[cfg(all(mesh, remote))]
fn dev_cook_of(cooker: &Cooker, project: &Project) -> crate::CookReport {
    cooker
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Development,
            None,
        )
        .unwrap()
}

/// APIPE-09's second-machine test against an HTTP cache on the loopback server (APIPE-22).
#[cfg(all(mesh, remote))]
#[test]
fn remote_shared_cache_serves_a_second_machine() {
    use euc_ddc_remote::loopback::LoopbackServer;

    let server = LoopbackServer::start();
    let url = server.url("/team/ddc");
    let ci = Project::new("remote-ci");
    let dev = Project::new("remote-dev");
    fill(&ci);

    // The CI machine writes, off its cook workers; the cook drains the queue before reporting.
    let first = dev_cook_of(&shared_cooker(&ci, &url, true).unwrap(), &ci);
    assert!(first.errors().is_empty(), "{:?}", first.errors());
    assert!(first.ddc.puts > 0);
    assert_eq!(first.ddc.shared_puts, first.ddc.puts, "{:?}", first.ddc);
    assert_eq!(first.ddc.shared_dropped, 0);
    assert_eq!(first.shared_cache, Some((url.clone(), true)));
    assert_eq!(first.shared_cache_warning, None);
    let objects = server.objects();
    assert!(!objects.is_empty());
    assert!(objects
        .keys()
        .all(|p| p.starts_with("/team/ddc/v1/entries/")));

    // The developer machine reads: one batched lookup, then GETs for its hits; it never writes.
    copy_checkout(&ci.content(), &dev.content());
    server.clear_requests();
    let second = dev_cook_of(&shared_cooker(&dev, &url, false).unwrap(), &dev);
    assert!(second.errors().is_empty(), "{:?}", second.errors());
    assert_eq!(second.ddc.misses, 0, "{:?}", second.ddc);
    assert_eq!(second.ddc.shared_hits, first.ddc.puts);
    assert!(second.ddc.shared_lookups > 0);
    assert_eq!((second.ddc.puts, second.ddc.shared_puts), (0, 0));
    let log = server.requests();
    assert!(
        log.iter().all(|r| r.method != "PUT"),
        "a reader never writes"
    );
    assert_eq!(server.objects(), objects);
    let hashes = |report: &crate::CookReport| -> Vec<ContentHash> {
        report.artifacts().map(|a| a.hash).collect()
    };
    assert_eq!(hashes(&first), hashes(&second));
    assert!(second.artifacts().all(|a| a.cache_hit));
}

/// APIPE-09's write policy against the loopback server: a reader never fails for the remote, a
/// writer fails at open when it cannot reach it, and a corrupt remote entry is a miss that is
/// neither kept nor mended by a reader.
#[cfg(all(mesh, remote))]
#[test]
fn remote_shared_cache_write_policy() {
    use euc_ddc_remote::loopback::LoopbackServer;

    // A port nothing listens on.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let unreachable = format!("http://127.0.0.1:{closed}/ddc");
    let project = Project::new("remote-policy");
    fill(&project);

    // A reader opens without a request and cooks locally when every request fails.
    let cooker = shared_cooker(&project, &unreachable, false).unwrap();
    assert_eq!(cooker.shared_cache_warning(), None);
    let report = dev_cook_of(&cooker, &project);
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    assert!(report.ddc.shared_errors > 0);
    assert!(report.ddc.puts > 0);
    // A writer that cannot reach it fails before it cooks.
    let err = shared_cooker(&project, &unreachable, true).err().unwrap();
    assert!(err.to_string().contains("first request"), "{err}");

    // Every remote entry corrupted: a second machine's reader misses, cooks, and leaves the
    // remote as it found it.
    let server = LoopbackServer::start();
    let url = server.url("/ddc");
    let ci = Project::new("remote-corrupt-ci");
    fill(&ci);
    dev_cook_of(&shared_cooker(&ci, &url, true).unwrap(), &ci);
    for (path, mut bytes) in server.objects() {
        *bytes.last_mut().unwrap() ^= 1;
        server.set_object(&path, bytes);
    }
    let corrupted = server.objects();
    let dev = Project::new("remote-corrupt-dev");
    copy_checkout(&ci.content(), &dev.content());
    let report = dev_cook_of(&shared_cooker(&dev, &url, false).unwrap(), &dev);
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    assert!(report.ddc.shared_corrupt > 0);
    assert_eq!(report.ddc.shared_hits, 0);
    assert_eq!(server.objects(), corrupted);
    // A writer that cooks those keys (its local cache is empty, so the corrupt entries are
    // misses) puts over them. A writer's local hit does not mend one: it checks presence, not
    // bytes, as APIPE-09's folder share does.
    let writer = Project::new("remote-corrupt-w");
    copy_checkout(&ci.content(), &writer.content());
    let mended = dev_cook_of(&shared_cooker(&writer, &url, true).unwrap(), &writer);
    assert!(mended.ddc.shared_puts > 0, "{:?}", mended.ddc);
    assert!(server
        .objects()
        .iter()
        .all(|(path, bytes)| corrupted.get(path) != Some(bytes)));
}

#[cfg(mesh)]
#[test]
fn double_cook_passes_the_built_in_steps_and_writes_nothing() {
    let project = Project::new("double");
    fill(&project);
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cooker
        .double_cook(&mut db, &CookTarget::pc_client())
        .unwrap();
    assert!(report.ok(), "{:?}", report.mismatches);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.sources, 6);
    assert!(report.artifacts >= report.sources);
    assert!(report.lines()[0].contains("0 determinism mismatches"));
    let stats = cooker.ddc().stats();
    assert_eq!((stats.puts, stats.hits, stats.entries), (0, 0, 0));

    // A source that fails both times is a content error, not a determinism one.
    project.write("props/broken.gltf", b"{ not gltf");
    let report = cooker
        .double_cook(&mut db, &CookTarget::pc_client())
        .unwrap();
    assert!(report.ok());
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(report.errors[0].starts_with("props/broken.gltf"));
}

/// The harness gate: a step whose output is not a function of its inputs is caught.
#[test]
fn a_nondeterministic_processor_is_caught() {
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::{CookCtx, CookStep, StepError, StepInputs};

    /// Appends how many times it has run: what a clock or an unseeded RNG does to a cook.
    struct Drifts(AtomicU64);
    impl CookStep for Drifts {
        fn name(&self) -> &'static str {
            "test.drifts"
        }
        fn version(&self) -> u32 {
            1
        }
        fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
            let mut out = ctx.input("mesh")?.to_vec();
            out.extend(self.0.fetch_add(1, Ordering::Relaxed).to_le_bytes());
            Ok(out)
        }
    }
    struct Honest;
    impl CookStep for Honest {
        fn name(&self) -> &'static str {
            "test.honest"
        }
        fn version(&self) -> u32 {
            1
        }
        fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
            let doubled = ctx.par_map(ctx.input("mesh")?, |b| b.wrapping_mul(2));
            Ok(doubled)
        }
    }

    let project = Project::new("drift");
    let settings = PipelineSettings {
        local_parallelism: 3,
        verify_sample_pct: 100,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
    let runner = cooker.step_runner();
    let mesh: Vec<u8> = (0..200).collect();
    let inputs = StepInputs::new().with("mesh", &mesh);

    let err = runner.run(&Drifts(AtomicU64::new(0)), &inputs).unwrap_err();
    assert!(matches!(err, StepError::NonDeterministic { .. }), "{err}");
    assert_eq!(cooker.ddc().stats().puts, 0, "a bad step is never cached");
    assert!(!runner
        .double_cook(&Drifts(AtomicU64::new(0)), &inputs)
        .unwrap()
        .same());
    let as_cook_error: crate::AssetError = err.into();
    assert!(as_cook_error.to_string().contains("not deterministic"));

    // The honest step passes, lands in the cooker's cache and is served from it.
    let out = runner.run(&Honest, &inputs).unwrap();
    assert_eq!((out.cache_hit, out.verified), (false, Some(true)));
    assert!(cooker.ddc().contains(&out.key));
    assert!(runner.run(&Honest, &inputs).unwrap().cache_hit);
}

/// APIPE-30: the cooker's step runner keys per-host steps on the full host triple and a maths
/// fingerprint that every build has, `opus` or not (this test runs in both).
#[test]
fn step_runner_keys_per_host_steps_on_the_full_triple_and_maths() {
    use crate::{CookCtx, CookStep, Determinism, StepInputs, StepRunner};

    struct PerHost;
    impl CookStep for PerHost {
        fn name(&self) -> &'static str {
            "test.per_host"
        }
        fn version(&self) -> u32 {
            1
        }
        fn determinism(&self) -> Determinism {
            Determinism::PerHost
        }
        fn run(&self, _: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
            Ok(vec![1])
        }
    }

    let tag = std::str::from_utf8(euc_ddc::host_tag()).unwrap();
    let triple = crate::audio_cook::host_triple();
    assert_eq!(triple, euc_ddc::host_triple());
    assert_eq!(triple.split('-').count(), 3, "{triple}");
    assert!(tag.starts_with(&format!("{triple}; math ")), "{tag}");
    let math = tag.rsplit_once("math ").unwrap().1;
    assert_eq!(math.len(), 64, "{tag}");
    assert_ne!(math, "none");

    let project = Project::new("per-host-tag");
    let cooker = project.cooker();
    let inputs = StepInputs::new().with("mesh", b"abc");
    let ours = cooker.step_runner().key(&PerHost, &inputs);
    // The same host gives the same key, through the cooker or any runner on its cache.
    assert_eq!(ours, cooker.step_runner().key(&PerHost, &inputs));
    let tagged = |tag: &str| {
        StepRunner::new(std::sync::Arc::clone(cooker.step_runner().ddc()))
            .with_host_tag(tag.as_bytes())
            .key(&PerHost, &inputs)
    };
    assert_eq!(ours, tagged(tag));
    // APIPE-09's tag, which left out the C runtime, is not this one.
    let old = format!(
        "{}-{} {}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        crate::audio_cook::host_math_hex()
    );
    assert_ne!(ours, tagged(&old));
}

// Needs the source importers (APIPE-41).
#[cfg(import)]
#[test]
fn an_unknown_texture_usage_is_refused() {
    let project = Project::new("usage-typo");
    project.write(
        "sprites/hero.png",
        &encode_png(1, 1, &[1, 2, 3, 255]).unwrap(),
    );
    mark_usage(&project, "sprites/hero.png", "pixle");
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    let errors = report.errors();
    assert!(errors.iter().any(|e| e.contains("pixle")), "{errors:?}");
    // A folder read refuses it too.
    use crate::content::{Content, ContentSource};
    let mut folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    folder.set_placeholders(false);
    let refused = folder.texture("sprites/hero.png").unwrap_err();
    assert!(refused.to_string().contains("pixle"), "{refused}");
}

/// The keys a cook gives a PNG, a scene and a sound with fixed ids (APIPE-35): a change to any
/// key input shows here. A KTX2's key is the same whatever `cook.color_images` says, as its
/// levels are made already.
#[cfg(mesh)]
#[test]
fn png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default() {
    let project = Project::new("pinned-keys-35");
    fill(&project);
    let normal = crate::cook_texture(
        &crate::TextureIr {
            name: "bump_n".into(),
            width: 4,
            height: 4,
            pixels: crate::Pixels::Rgba8(vec![128; 64]),
            srgb: false,
        },
        crate::TextureUsage::Color,
        crate::Compression::Uncompressed,
        false,
    )
    .unwrap();
    project.write(
        "textures/bump_n.ktx2",
        &crate::encode_ktx2(&normal).unwrap(),
    );
    let cooker = project.cooker();
    dev_cook(&project, &cooker);
    let paths = [
        (
            "textures/wall.png",
            0x0190_0000_0000_7000_8000_0000_0000_0011u128,
        ),
        ("props/tri.gltf", 0x0190_0000_0000_7000_8000_0000_0000_0012),
        ("sounds/blip.wav", 0x0190_0000_0000_7000_8000_0000_0000_0013),
        (
            "textures/bump_n.ktx2",
            0x0190_0000_0000_7000_8000_0000_0000_0014,
        ),
    ];
    for (path, id) in paths {
        let meta_path = project.content().join(format!("{path}.meta"));
        let text = std::fs::read_to_string(&meta_path).unwrap();
        let mut meta = euc_asset_db::MetaFile::parse(&text, path).unwrap();
        meta.id = AssetId(id);
        meta.write(&meta_path).unwrap();
    }
    let db = project.db();
    let target = CookTarget::editor();
    let keys: Vec<String> = paths[..3]
        .iter()
        .map(|(path, _)| cooker.source_key_hex(&db, &target, path))
        .collect();
    assert_eq!(
        keys,
        [
            "6a985b531cd0afa4d57f319c34e1784b5d57e45d30864b0b76762e5b299ff5d5",
            // The scene's key moved when it began keying on its own `anim-processor` input
            // (APIPE-48); the PNG's and the sound's did not.
            "18a75650d23ab700de584f26933d603e00b7a2b60c39b0daf374e77e6a2108aa",
            // The sound's key moved once with the codec fingerprint's PCM16 scale (APIPE-34).
            // All three moved with TEXTURE_PROCESSOR_VERSION 4 (LGT-33): every source keys on
            // every processor's version, and again with version 5 (APIPE-14, multi-mode BC7)
            // and version 6 (APIPE-40, BC6H nudges more modes), and version 7 (APIPE-51, the
            // sRGB tables), and with GLTF_IMPORTER_VERSION 4 (APIPE-56), with or without `opus`.
            // A build without `opus` keys sounds on no Opus maths fingerprint (APIPE-41).
            if cfg!(opus_encode) {
                "6ce3ad3b56efda8f174c8779a05838f484da0cda534772d24f7a7364d0f19f32"
            } else {
                "cb358fa8b19c22af93d73909a942eebecc044e72fa66e348f5a9c10074aa60a4"
            },
        ]
    );
    let exact = cooker_with(&project, crate::ColorImages::Exact);
    let filtered = cooker_with(&project, crate::ColorImages::Filtered);
    assert_eq!(
        exact.source_key_hex(&db, &target, "textures/bump_n.ktx2"),
        filtered.source_key_hex(&db, &target, "textures/bump_n.ktx2"),
    );
    // A name-rule normal map that is not a KTX2 does change key under exact.
    assert_ne!(
        exact.source_key_hex(&db, &target, "textures/wall_n.png"),
        filtered.source_key_hex(&db, &target, "textures/wall_n.png"),
    );
}

/// A bump of the animation processor's version changes the key of a scene, the only source
/// with clips, and of no texture or sound, so it recooks clips and nothing else (APIPE-48).
#[cfg(mesh)]
#[test]
fn the_anim_version_keys_scenes_only() {
    let project = Project::new("anim-version-keys");
    fill(&project);
    let cooker = project.cooker();
    dev_cook(&project, &cooker);
    let db = project.db();
    let target = CookTarget::editor();
    let at = |path: &str, version: u32| cooker.source_key_hex_at(&db, &target, path, version);
    let now = crate::ANIM_PROCESSOR_VERSION;
    assert_ne!(at("props/tri.gltf", now), at("props/tri.gltf", now + 1));
    for path in ["textures/wall.png", "sounds/blip.wav"] {
        assert_eq!(at(path, now), at(path, now + 1), "{path}");
    }
    assert_eq!(
        at("props/tri.gltf", now),
        cooker.source_key_hex(&db, &target, "props/tri.gltf")
    );
}

/// A WAV of the given sample format and raw data.
fn wav_bytes(format: u16, bits: u16, channels: u16, rate: u32, data: &[u8]) -> Vec<u8> {
    let block = channels * bits / 8;
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(format.to_le_bytes());
    b.extend(channels.to_le_bytes());
    b.extend(rate.to_le_bytes());
    b.extend((rate * u32::from(block)).to_le_bytes());
    b.extend(block.to_le_bytes());
    b.extend(bits.to_le_bytes());
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    b
}

fn cook_dev(project: &Project) -> crate::CookReport {
    project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap()
}

/// APIPE-34, item 7 and its ruling: a NaN or infinity in the source is refused, naming the asset,
/// the channel and the first bad sample, never written as silence.
#[test]
#[cfg_attr(miri, ignore)]
fn a_non_finite_sample_is_refused_by_asset_channel_and_index() {
    for (name, bad) in [
        ("nan", f32::NAN),
        ("inf", f32::INFINITY),
        ("-inf", f32::NEG_INFINITY),
    ] {
        let project = Project::new(&format!("audio-non-finite-{name}"));
        let mut samples = vec![0.25f32; 2 * 4_800];
        samples[2 * 3 + 1] = bad;
        samples[2 * 9] = bad;
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        project.write("sounds/bad.wav", &wav_bytes(3, 32, 2, 48_000, &data));
        let errors = cook_dev(&project).errors();
        assert_eq!(errors.len(), 1, "{errors:?}");
        let expected = format!("sample 3 of channel 1 is {bad}");
        assert!(
            errors[0].starts_with("sounds/bad.wav: ") && errors[0].contains(&expected),
            "{name}: {errors:?}"
        );
    }
}

/// APIPE-34, item 11: PCM16 full scale is a WAV's 32768, so a 16-bit WAV cooks to PCM16 and
/// decodes back to its own samples exactly, the extremes included.
#[test]
#[cfg_attr(miri, ignore)]
fn a_sixteen_bit_wav_goes_through_the_cook_exactly() {
    let project = Project::new("audio-exact-16");
    let values: Vec<i16> = (0..4_800)
        .map(|i| match i {
            0 => i16::MIN,
            1 => i16::MAX,
            _ => ((i * 7919) % 65_536 - 32_768) as i16,
        })
        .collect();
    let data: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    project.write("sounds/exact.wav", &wav_bytes(1, 16, 1, 48_000, &data));
    let report = cook_dev(&project);
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let media = &artifact(&report, "sounds/exact.wav").bytes;
    let (back, format) = euc_audio_codec::decode_media(media).unwrap();
    assert_eq!(format.codec, euc_audio_codec::MediaCodec::Pcm16);
    let expected: Vec<f32> = values.iter().map(|v| f32::from(*v) / 32768.0).collect();
    assert_eq!(back, expected);
}

/// APIPE-34, item 3: only a sound that may cook to Opus is keyed by this host's maths.
#[test]
fn only_a_sound_that_may_cook_to_opus_is_keyed_per_host() {
    use crate::audio_cook::{audio_output_key, host_math_hex, OpusCookSettings};
    let meta = |codec: &str| {
        let mut importer = euc_asset_db::ImporterMeta::default();
        importer.settings.insert(
            "codec".into(),
            euc_reflect::settings::SettingValue::Text(codec.into()),
        );
        importer
    };
    let on = OpusCookSettings::default();
    let off = OpusCookSettings {
        cook_opus: false,
        ..Default::default()
    };
    let per_host = |key: String| key.contains(host_math_hex());
    assert!(!per_host(audio_output_key(Some(&meta("pcm16")), &on)));
    assert!(!per_host(audio_output_key(Some(&meta("ima_adpcm")), &on)));
    assert!(!per_host(audio_output_key(Some(&meta("auto")), &off)));
    assert!(per_host(audio_output_key(Some(&meta("opus")), &on)));
    assert!(per_host(audio_output_key(Some(&meta("auto")), &on)));
    assert!(per_host(audio_output_key(None, &on)));
    // Every key names the codec's fingerprint.
    assert!(audio_output_key(Some(&meta("pcm16")), &on).contains(euc_audio_codec::FINGERPRINT));
}

/// ADB-09: two cooks of the same sources write the same `.mreg`, byte for byte. The second takes
/// every artifact from the cache, so the registry is built again from cached outputs.
#[test]
#[cfg_attr(miri, ignore)]
fn the_registry_is_the_same_on_a_second_cook() {
    let project = Project::new("mreg-twice");
    project.write("data/tuning.ron", b"(speed: 3)");
    project.write("data/other.ron", b"(jump: 2)");
    project.write("sounds/click.wav", &tone_wav(2_000, 48_000, 1, false));
    let mut db = project.db();
    let mut registry = |name: &str| {
        let out = project.0.join(name);
        let report = project
            .cooker()
            .cook(
                &mut db,
                &CookTarget::editor(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        assert!(report.errors().is_empty(), "{:?}", report.errors());
        std::fs::read(report.registry.expect("a registry")).unwrap()
    };
    let first = registry("out-a");
    let second = registry("out-b");
    assert!(!first.is_empty());
    assert_eq!(first, second);
}

/// IO-14 review, S6: a whole cook over content holding links out of its folder: a source that is
/// such a link, an `.mtl` the OBJ names that is one, and a texture that `.mtl` names that is one.
/// None of the outside bytes reach the cook's output, its DDC or the database; the inside files
/// still cook, and `Content::exists` does not see the links.
#[cfg(all(mesh, unix))]
#[test]
fn a_cook_never_reads_through_a_link_out_of_the_content() {
    use crate::content::{Content, ContentSource};
    use std::os::unix::fs::symlink;
    let project = Project::new("links-out");
    let outside = project.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    // Outside texels no inside texture has, and an outside material with its own name.
    let secret: Vec<u8> = (0..8 * 8).flat_map(|_| [7u8, 77, 177, 255]).collect();
    std::fs::write(
        outside.join("secret.png"),
        encode_png(8, 8, &secret).unwrap(),
    )
    .unwrap();
    std::fs::write(
        outside.join("secret.mtl"),
        b"newmtl smuggled\nKd 0.1 0.2 0.3\nmap_Kd photo.png\n",
    )
    .unwrap();
    let inside: Vec<u8> = (0..8 * 8).flat_map(|i| [i as u8, 128, 64, 255]).collect();
    project.write("textures/wall.png", &encode_png(8, 8, &inside).unwrap());
    project.write(
        "props/crate.obj",
        b"mtllib leak.mtl\nmtllib wood.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nusemtl wood\nf 1 2 3 4\n",
    );
    project.write(
        "props/wood.mtl",
        b"newmtl wood\nKd 0.5 0.4 0.3\nmap_Kd away.png\n",
    );
    let content = project.content();
    symlink(
        outside.join("secret.png"),
        content.join("textures/leak.png"),
    )
    .unwrap();
    symlink(outside.join("secret.mtl"), content.join("props/leak.mtl")).unwrap();
    symlink(outside.join("secret.png"), content.join("props/away.png")).unwrap();
    let cooker = project.cooker();
    let mut db = project.db();
    let out = project.0.join("out");
    let report = cooker
        .cook(
            &mut db,
            &CookTarget::editor(),
            CookMode::Development,
            Some(&out),
        )
        .unwrap();
    // The inside texture cooks; the linked source gives no artifact.
    let wall = CookedTexture::decode(&artifact(&report, "textures/wall.png").bytes).unwrap();
    assert_eq!((wall.width, wall.height), (8, 8));
    assert!(report
        .sources
        .iter()
        .filter(|s| s.path.contains("leak") || s.path.contains("away"))
        .all(|s| s.artifacts.is_empty()));
    // No artifact holds the outside texels or names the outside material.
    let secret_rgba = |bytes: &[u8]| {
        CookedTexture::decode(bytes)
            .ok()
            .and_then(|t| t.level_rgba8(0).ok())
            .is_some_and(|rgba| rgba == secret)
    };
    for source in &report.sources {
        for a in &source.artifacts {
            assert!(!secret_rgba(&a.bytes), "{}: outside texels", source.path);
            assert!(
                !a.bytes.windows(8).any(|w| w == b"smuggled"),
                "{}: outside material",
                source.path
            );
        }
    }
    // Nor does any file the cook wrote: its output, its DDC or its database.
    let mut stack = vec![project.0.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.starts_with(&outside) || path.starts_with(&content) {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                assert!(
                    !bytes.windows(8).any(|w| w == b"smuggled"),
                    "{}",
                    path.display()
                );
            }
        }
    }
    // The content's own `exists` refuses the links too, and sees the inside file.
    let opened = Content::open(ContentSource::Folder(content.clone())).unwrap();
    assert!(opened.exists("textures/wall.png"));
    for link in ["textures/leak.png", "props/leak.mtl", "props/away.png"] {
        assert!(!opened.exists(link), "{link}");
    }
    assert!(!opened.exists("../outside/secret.png"));
}

/// A mesh processor for the hook's tests (LGT-30): writes, for each mesh, the sub-asset kinds
/// it is given, each holding the mesh's name, whether it is skinned and its cooked size; or
/// fails.
#[cfg(mesh)]
struct Probe {
    kinds: Vec<&'static str>,
    fail: bool,
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(mesh)]
impl Probe {
    fn new(kinds: &[&'static str]) -> Self {
        Self {
            kinds: kinds.to_vec(),
            fail: false,
            calls: Default::default(),
        }
    }
}

#[cfg(mesh)]
impl crate::MeshProcessor for Probe {
    fn name(&self) -> &str {
        "test.probe"
    }
    fn key(&self) -> Vec<u8> {
        format!("{:?}", self.kinds).into_bytes()
    }
    fn process(
        &self,
        ctx: &crate::MeshProcessorCtx<'_>,
        mesh: &crate::MeshProcessorInput<'_>,
    ) -> Result<Vec<crate::MeshProcessorOutput>, String> {
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.fail {
            return Err("no".into());
        }
        // The cooked bytes are the mesh's own artifact's.
        assert_eq!(
            decode_cooked_mesh(mesh.cooked).unwrap().indices.len(),
            mesh.mesh.indices.len()
        );
        let _ = ctx.runner();
        ctx.warn(format!("{} probed", mesh.mesh.name));
        Ok(self
            .kinds
            .iter()
            .map(|kind| crate::MeshProcessorOutput {
                kind,
                type_id: "test.probe",
                bytes: format!(
                    "{} {} {} {}",
                    mesh.mesh.name,
                    mesh.mesh.is_skinned(),
                    mesh.cooked.len(),
                    mesh.importer.name
                )
                .into_bytes(),
            })
            .collect())
    }
}

#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn mesh_processors_write_sub_assets_beside_each_mesh() {
    let id = AssetId(0x0190_0000_0000_7000_8000_0000_0000_0043);
    let project = Project::new("mesh-processors");
    project.write("props/crate.glb", &two_boxes());
    project.write("chars/rig.glb", &crate::gltf_import::tests::skinned_glb());
    scene_meta(&project, "props/crate.glb", Some(id), &[]);
    let mut cooker = project.cooker();
    let probe = Probe::new(&["probe", "extra"]);
    let calls = std::sync::Arc::clone(&probe.calls);
    cooker.add_mesh_processor(Box::new(probe));
    let report = dev_cook(&project, &cooker);
    let crate_cook = report
        .sources
        .iter()
        .find(|s| s.path == "props/crate.glb")
        .unwrap();
    assert!(crate_cook.error.is_none(), "{:?}", crate_cook.error);
    let mesh = crate_cook
        .artifacts
        .iter()
        .find(|a| a.type_id == types::MESH)
        .unwrap();
    let mesh_name = mesh.name.clone();
    for kind in ["probe", "extra"] {
        let out = crate_cook
            .artifacts
            .iter()
            .find(|a| a.sub_path.as_deref() == Some(&format!("{kind}/{mesh_name}")))
            .unwrap_or_else(|| panic!("{kind}"));
        assert_eq!(out.id, AssetId::derive(id, &format!("{kind}/{mesh_name}")));
        assert_eq!(out.type_id, "test.probe");
        assert_eq!(
            String::from_utf8(out.bytes.clone()).unwrap(),
            format!("{mesh_name} false {} gltf", mesh.bytes.len())
        );
    }
    assert!(crate_cook.warnings.contains(&format!(
        "test.probe on mesh {mesh_name}: {mesh_name} probed"
    )));
    // A skinned mesh reaches the processor with its joints: the processor decides.
    let rig = report
        .sources
        .iter()
        .find(|s| s.path == "chars/rig.glb")
        .unwrap();
    let probe = rig
        .artifacts
        .iter()
        .find(|a| {
            a.sub_path
                .as_deref()
                .is_some_and(|p| p.starts_with("probe/"))
        })
        .unwrap();
    assert!(String::from_utf8(probe.bytes.clone())
        .unwrap()
        .contains(" true "));
    // The scene record caches the outputs: a second cook runs no processor.
    let before = calls.load(std::sync::atomic::Ordering::Relaxed);
    assert!(before >= 2);
    let again = dev_cook(&project, &cooker);
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), before);
    let probes = |r: &crate::CookReport| -> Vec<(AssetId, Vec<u8>, bool)> {
        r.artifacts()
            .filter(|a| a.type_id == "test.probe")
            .map(|a| (a.id, a.bytes.clone(), a.cache_hit))
            .collect()
    };
    assert!(probes(&again).iter().all(|(_, _, hit)| *hit));
    assert_eq!(
        probes(&again)
            .into_iter()
            .map(|(id, b, _)| (id, b))
            .collect::<Vec<_>>(),
        probes(&report)
            .into_iter()
            .map(|(id, b, _)| (id, b))
            .collect::<Vec<_>>()
    );
    // The double cook runs them past the cache and finds the same bytes.
    let double = cooker
        .double_cook(&mut project.db(), &CookTarget::editor())
        .unwrap();
    assert!(double.ok(), "{:?}", double.lines());
}

#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn a_mesh_processor_changes_only_scene_keys() {
    let project = Project::new("mesh-processor-keys");
    fill(&project);
    let plain = project.cooker();
    let mut with = project.cooker();
    with.add_mesh_processor(Box::new(Probe::new(&["probe"])));
    let mut other = project.cooker();
    other.add_mesh_processor(Box::new(Probe::new(&["other"])));
    let mut db = project.db();
    plain.register_sources(&mut db).unwrap();
    let target = CookTarget::editor();
    for path in ["textures/wall.png", "sounds/blip.wav", "data/tuning.ron"] {
        let key = plain.source_key_hex(&db, &target, path);
        assert_eq!(key, with.source_key_hex(&db, &target, path), "{path}");
    }
    for path in ["chars/rig.glb", "props/tri.gltf"] {
        let a = plain.source_key_hex(&db, &target, path);
        let b = with.source_key_hex(&db, &target, path);
        let c = other.source_key_hex(&db, &target, path);
        assert!(a != b && b != c && a != c, "{path}");
    }
}

#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn bad_mesh_processor_outputs_fail_the_source() {
    let cases: Vec<(&str, Probe, &str)> = vec![
        (
            "builtin",
            Probe::new(&["collider"]),
            "one the scene cook writes",
        ),
        ("word", Probe::new(&["Bad/kind"]), "not a lowercase word"),
        ("twice", Probe::new(&["same", "same"]), "written twice"),
        (
            "fails",
            Probe {
                fail: true,
                ..Probe::new(&["probe"])
            },
            ": no",
        ),
    ];
    for (name, probe, why) in cases {
        let project = Project::new(&format!("mesh-processor-bad-{name}"));
        project.write("props/crate.glb", &two_boxes());
        let mut cooker = project.cooker();
        cooker.add_mesh_processor(Box::new(probe));
        let report = dev_cook(&project, &cooker);
        let source = report
            .sources
            .iter()
            .find(|s| s.path == "props/crate.glb")
            .unwrap();
        let error = source.error.as_deref().unwrap_or_default();
        assert!(
            error.contains("mesh processor test.probe on mesh") && error.contains(why),
            "{name}: {error}"
        );
    }
}

/// APIPE-38: the `web-client` target cooks BC textures as on PC, keeps sounds Opus, and writes
/// its package in range chunks of `cook.web_range_chunk_kb`, no block crossing a chunk's end.
#[cfg(all(mesh, opus_encode))]
#[test]
#[cfg_attr(miri, ignore)]
fn the_web_client_cooks_bc_and_opus_in_range_chunks() {
    use crate::content::{Content, ContentSource};
    use euc_io::package::{PackageReader, VerifyMode};
    let project = Project::new("web-client");
    let texels: Vec<u8> = (0..64 * 64)
        .flat_map(|i| [(i * 5) as u8, 255 - (i * 3) as u8, (i * 7) as u8, 255])
        .collect();
    project.write("textures/wall.png", &encode_png(64, 64, &texels).unwrap());
    project.write("textures/wall_n.png", &encode_png(64, 64, &texels).unwrap());
    project.write("sounds/wind.wav", &tone_wav(96_000, 48_000, 2, false));
    audio_meta(&project, "sounds/wind.wav", &[("codec", text("opus"))]);
    let settings = PipelineSettings {
        local_parallelism: 2,
        hot_reload_debounce_ms: 0,
        ddc_local_max_gb: 1,
        web_range_chunk_kb: 64,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
    let out = project.0.join("out");
    let target = CookTarget::preset("web-client").unwrap();
    assert_eq!(target, CookTarget::web_client());
    assert_ne!(target.key(), CookTarget::pc_client().key());
    let report = cooker
        .cook(&mut project.db(), &target, CookMode::Playtest, Some(&out))
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    assert_eq!(
        cooked_format(&report, "sounds/wind.wav").codec,
        euc_audio_codec::MediaCodec::Opus
    );

    let dir = out.join("web-client");
    let reader = PackageReader::open(&dir.join(crate::PACKAGE_FILE), VerifyMode::Always).unwrap();
    let header = reader.header().clone();
    assert_eq!(header.range_chunks(), Some(64 * 1024));
    assert_eq!(header.platform, euc_io::package::type_code("web"));
    // The block hash table, so a browser checks each signed block it fetches (IO-22).
    assert_ne!(header.flags & euc_io::package::FLAG_BLOCK_LEAVES, 0);
    assert_eq!(
        reader.block_leaves().map(<[_]>::len),
        Some(reader.blocks().len())
    );
    for block in reader.blocks() {
        let chunks = header
            .chunks_for(block.offset, u64::from(block.csize))
            .unwrap();
        assert_eq!(chunks.end - chunks.start, 1, "{block:?} crosses a chunk");
    }
    let package = Content::open(ContentSource::at(&dir)).unwrap();
    for (path, format) in [
        ("textures/wall.png", TextureFormat::Bc7Srgb),
        ("textures/wall_n.png", TextureFormat::Bc5),
    ] {
        assert_eq!(
            package.cooked_texture(path).unwrap().format,
            format,
            "{path}"
        );
    }

    // The same content for PC writes a package without range chunks.
    let pc = Cooker::with_settings(&project.0, &project.content(), PipelineSettings::default())
        .unwrap()
        .cook(
            &mut project.db(),
            &CookTarget::pc_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(pc.errors().is_empty(), "{:?}", pc.errors());
    let pc = PackageReader::open(
        &out.join("pc-client").join(crate::PACKAGE_FILE),
        VerifyMode::Always,
    )
    .unwrap();
    assert_eq!(pc.header().range_chunks(), None);
    // Every release cook writes leaves, since packaging signs every package and signing needs
    // them (IO-25; before it, only the web-client cook did).
    assert_ne!(pc.header().flags & euc_io::package::FLAG_BLOCK_LEAVES, 0);
    assert_eq!(pc.block_leaves().map(<[_]>::len), Some(pc.blocks().len()));
    assert_ne!(pc.header().build_id, header.build_id);
    // A server cook too.
    let server = Cooker::with_settings(&project.0, &project.content(), PipelineSettings::default())
        .unwrap()
        .cook(
            &mut project.db(),
            &CookTarget::pc_server(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(server.errors().is_empty(), "{:?}", server.errors());
    let server = PackageReader::open(
        &out.join("pc-server").join(crate::PACKAGE_FILE),
        VerifyMode::Always,
    )
    .unwrap();
    assert_ne!(
        server.header().flags & euc_io::package::FLAG_BLOCK_LEAVES,
        0
    );
}

/// APIPE-50a: `web-client-etc2` cooks ETC2 and EAC RG11 textures in range chunks as
/// `web-client` does, and the four older targets keep the keys they had (ruling C5), so adding
/// the target recooks nothing. Measured for C5: none of its artifacts reach `web-client`'s
/// cache entries, since every artifact's key holds the target's fingerprint, which names it.
#[cfg(all(mesh, opus_encode))]
#[test]
#[cfg_attr(miri, ignore)]
fn the_web_client_etc2_cooks_etc2_and_keeps_every_other_targets_key() {
    use crate::content::{Content, ContentSource};
    use euc_io::package::{PackageReader, VerifyMode};
    let pinned = [
        (
            "editor",
            "editor|pc|high|editor|Uncompressed|true|true|true",
        ),
        ("pc-client", "pc-client|pc|high|client|Block|true|true|true"),
        (
            "pc-server",
            "pc-server|pc|high|server|Uncompressed|true|false|false",
        ),
        (
            "web-client",
            "web-client|web|high|client|Block|true|true|true|range-chunks",
        ),
        (
            "web-client-etc2",
            "web-client-etc2|web|high|client|Etc2|true|true|true|range-chunks",
        ),
    ];
    assert_eq!(CookTarget::PRESETS.len(), pinned.len());
    for (name, fingerprint) in pinned {
        let target = CookTarget::preset(name).unwrap();
        assert_eq!(
            String::from_utf8(target.fingerprint()).unwrap(),
            fingerprint
        );
        assert_eq!(
            target.key(),
            euc_asset_db::CookTargetKey(ContentHash::of(fingerprint.as_bytes()).prefix_u64())
        );
    }
    let keys = [
        CookTarget::editor().key().0,
        CookTarget::pc_client().key().0,
        CookTarget::pc_server().key().0,
        CookTarget::web_client().key().0,
    ];
    assert_eq!(keys, PINNED_TARGET_KEYS, "{keys:#x?}");

    let project = Project::new("web-client-etc2");
    let texels: Vec<u8> = (0..64 * 64)
        .flat_map(|i| [(i * 5) as u8, 255 - (i * 3) as u8, (i * 7) as u8, 255])
        .collect();
    project.write("textures/wall.png", &encode_png(64, 64, &texels).unwrap());
    project.write("textures/wall_n.png", &encode_png(64, 64, &texels).unwrap());
    let sky: Vec<f32> = (0..64 * 64)
        .flat_map(|i| [i as f32 * 0.01, 2.0, 0.5, 1.0])
        .collect();
    project.write(
        "sky/glow.exr",
        &crate::encode_exr(64, 64, &sky, true).unwrap(),
    );
    project.write("sounds/wind.wav", &tone_wav(96_000, 48_000, 2, false));
    audio_meta(&project, "sounds/wind.wav", &[("codec", text("opus"))]);
    let settings = PipelineSettings {
        local_parallelism: 2,
        hot_reload_debounce_ms: 0,
        ddc_local_max_gb: 1,
        web_range_chunk_kb: 64,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
    let out = project.0.join("out");
    let mut db = project.db();
    let web = cooker
        .cook(
            &mut db,
            &CookTarget::web_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(web.errors().is_empty(), "{:?}", web.errors());
    let report = cooker
        .cook(
            &mut db,
            &CookTarget::web_client_etc2(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    assert_eq!(report.ddc.hits, 0, "{:?}", report.ddc);
    let dir = out.join("web-client-etc2");
    let reader = PackageReader::open(&dir.join(crate::PACKAGE_FILE), VerifyMode::Always).unwrap();
    assert_eq!(reader.header().range_chunks(), Some(64 * 1024));
    assert_eq!(reader.header().platform, euc_io::package::type_code("web"));
    let package = Content::open(ContentSource::at(&dir)).unwrap();
    for (path, format) in [
        ("textures/wall.png", TextureFormat::Etc2Rgb8Srgb),
        ("textures/wall_n.png", TextureFormat::EacRg11),
        ("sky/glow.exr", TextureFormat::Rgb9e5),
    ] {
        assert_eq!(
            package.cooked_texture(path).unwrap().format,
            format,
            "{path}"
        );
    }
    assert_eq!(
        cooked_format(&report, "sounds/wind.wav").codec,
        euc_audio_codec::MediaCodec::Opus
    );
    // The report gives the HDR texture's bytes, raw and after zstd (ruling C6); `web-client`
    // reports neither.
    let hdr = |report: &crate::CookReport| {
        let sky = report
            .sources
            .iter()
            .find(|s| s.path == "sky/glow.exr")
            .unwrap();
        [
            euc_asset_db::metrics::HDR_BYTES,
            euc_asset_db::metrics::HDR_ZSTD_BYTES,
        ]
        .map(|k| sky.metrics.get(k).cloned())
    };
    let [raw, packed] = hdr(&report);
    eprintln!("web-client-etc2 HDR bytes: raw {raw:?}, zstd {packed:?}");
    assert!(raw.is_some() && packed.is_some());
    assert_eq!(hdr(&web), [None, None]);
}

/// The keys of `editor`, `pc-client`, `pc-server` and `web-client`, as they were before
/// `web-client-etc2` (APIPE-50 C5).
#[cfg(all(mesh, opus_encode))]
const PINNED_TARGET_KEYS: [u64; 4] = [
    0xfa68_a78f_b883_6752,
    0x8347_e74c_a2d5_a4b3,
    0xd9de_e177_d0d2_30ab,
    0x36cc_0ef7_713e_caa3,
];

#[test]
fn the_web_range_chunk_setting_is_whole_4_kib_units_in_range() {
    for (saved, read) in [
        (1024, 1024),
        (128, 128),
        (99, 96),
        (10, 64),
        (1 << 20, 65536),
    ] {
        let values = euc_reflect::settings::Values::from_ron(&format!(
            "{{\"cook.web_range_chunk_kb\": {saved}}}"
        ))
        .unwrap();
        assert_eq!(
            PipelineSettings::from_values(&values).web_range_chunk_kb,
            read,
            "{saved}"
        );
    }
    assert_eq!(PipelineSettings::default().web_range_chunk_kb, 1024);
}

/// IO-17: a web-client package carries a dependency index, and a browser fetches the start set
/// from it: a scene with its sub-assets and the texture it samples, not the rest. A path the
/// package lacks fails with its name; with no start content the whole package comes in.
#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn a_web_client_start_set_is_its_paths_with_everything_they_need() {
    use crate::content::{Content, ContentSource, DependencyIndex, DEPENDENCY_INDEX};
    use euc_io::package::{PackageHeader, PackageReader, HEADER_SIZE};
    use euc_io::ranged::{RangeFetcher, RangedBytes, RangedLimits};
    use std::ops::Range;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Later(Mutex<Vec<Range<u64>>>);
    impl RangeFetcher for Later {
        fn fetch(&self, range: Range<u64>) {
            self.0.lock().unwrap().push(range);
        }
    }
    fn open(file: &[u8]) -> (Content, Arc<RangedBytes>, Arc<Later>) {
        open_within(file, RangedLimits::default())
    }
    fn open_within(file: &[u8], limits: RangedLimits) -> (Content, Arc<RangedBytes>, Arc<Later>) {
        let later = Arc::new(Later::default());
        let header = PackageHeader::read(&file[..HEADER_SIZE as usize]).unwrap();
        let bytes = Arc::new(
            RangedBytes::new(
                crate::PACKAGE_FILE,
                file.len() as u64,
                file[..header.table_len() as usize].into(),
                Box::new(Arc::clone(&later)),
            )
            .unwrap()
            .with_limits(limits),
        );
        let content = Content::open(ContentSource::Ranged(Arc::clone(&bytes))).unwrap();
        (content, bytes, later)
    }
    // One frame: the fetches asked so far come back.
    fn frame(bytes: &RangedBytes, later: &Later, file: &[u8]) -> usize {
        let asked = std::mem::take(&mut *later.0.lock().unwrap());
        for range in &asked {
            bytes.deliver(
                range.start,
                Ok(file[range.start as usize..range.end as usize].to_vec()),
            );
        }
        asked.len()
    }

    let project = Project::new("web-start");
    // Noise, so each texture spans chunks of its own.
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut noise = |salt: u64| -> Vec<u8> {
        x ^= salt;
        (0..256 * 256 * 4)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                if i % 4 == 3 {
                    255
                } else {
                    (x >> 24) as u8
                }
            })
            .collect()
    };
    let wall = gltf_with_missing_image().replace("gone.png", "wall.png");
    project.write("props/wall.gltf", wall.as_bytes());
    project.write("props/tri.bin", &tri_bin(1.0));
    project.write("props/wall.png", &encode_png(256, 256, &noise(1)).unwrap());
    project.write(
        "textures/far.png",
        &encode_png(256, 256, &noise(2)).unwrap(),
    );
    let settings = PipelineSettings {
        local_parallelism: 2,
        hot_reload_debounce_ms: 0,
        ddc_local_max_gb: 1,
        web_range_chunk_kb: 64,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(&project.0, &project.content(), settings.clone()).unwrap();
    let out = project.0.join("out");
    let report = cooker
        .cook(
            &mut project.db(),
            &CookTarget::web_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let file = std::fs::read(out.join("web-client").join(crate::PACKAGE_FILE)).unwrap();
    let start_settings = PipelineSettings {
        start_content: vec!["props/wall.gltf".into()],
        ..settings
    };

    // The index: the scene needs its own assets and the texture it samples.
    let reader = PackageReader::from_bytes("p", file.clone(), VerifyMode::Always).unwrap();
    let index_id = reader.lookup_path(DEPENDENCY_INDEX).unwrap();
    let index = DependencyIndex::decode(&reader.read_level(index_id, 0).unwrap()).unwrap();
    let ids = |path: &str| -> Vec<AssetId> {
        let source = report.sources.iter().find(|s| s.path == path).unwrap();
        source.artifacts.iter().map(|a| a.id).collect()
    };
    let scene = &index.assets["props/wall.gltf"];
    assert!(ids("props/wall.gltf").len() > 1, "the scene has sub-assets");
    for id in ids("props/wall.gltf")
        .into_iter()
        .chain(ids("props/wall.png"))
    {
        assert!(scene.contains(&id), "{id} missing from {scene:?}");
    }
    for id in ids("textures/far.png") {
        assert!(!scene.contains(&id));
    }
    assert_eq!(index.assets["textures/far.png"], ids("textures/far.png"));
    assert_eq!(DependencyIndex::decode(&index.encode()).unwrap(), index);
    assert!(DependencyIndex::decode(&index.encode()[1..]).is_err());

    // The start set comes in over a few frames and the scene then loads whole.
    let (content, bytes, later) = open(&file);
    assert!(
        !content.exists(DEPENDENCY_INDEX),
        "the index is not content"
    );
    let start = ["props/wall.gltf".to_string()];
    let first = content.fetch_start(&start).unwrap();
    assert!(!first.done);
    assert_eq!(first.bytes_total, 0, "the index is still coming");
    let mut frames = 0;
    let progress = loop {
        frame(&bytes, &later, &file);
        frames += 1;
        let progress = content.fetch_start(&start).unwrap();
        if progress.done {
            break progress;
        }
        assert!(frames < 4, "{progress:?}");
    };
    assert_eq!(frames, 2, "the index, then the start set");
    assert_eq!(progress.bytes_in, progress.bytes_total);
    assert!(progress.bytes_total > 0);
    let header = bytes.header().clone();
    let whole = file.len() as u64 - header.data_off;
    assert!(progress.bytes_total < whole, "{progress:?} of {whole}");
    // far.png's full-size mip, its finest level (IO-06): its small mip tail sits with the
    // other assets' coarse levels and may share a chunk with them.
    let far_id = reader.lookup_path("textures/far.png").unwrap();
    let far_levels = reader.levels(far_id).unwrap().len() as u8;
    let far = reader.level_span(far_id, far_levels - 1).unwrap();
    assert!(
        !bytes.has(far.start, far.end - far.start),
        "far.png stays out"
    );
    assert_eq!(frame(&bytes, &later, &file), 0, "nothing more is asked for");
    content.scene("props/wall.gltf").unwrap();
    content.cooked_texture("props/wall.png").unwrap();

    // A path the package does not hold fails with its name.
    let (content, bytes, later) = open(&file);
    let gone = ["props/gone.gltf".to_string()];
    assert!(!content.fetch_start(&gone).unwrap().done);
    frame(&bytes, &later, &file);
    let error = content.fetch_start(&gone).unwrap_err().to_string();
    assert!(error.contains("props/gone.gltf"), "{error}");

    // No start content: the whole package, once the index says the cook named no start set
    // (IO-20).
    let (content, bytes, later) = open(&file);
    assert!(index.start.is_empty());
    assert_eq!(content.fetch_start(&[]).unwrap().bytes_total, 0);
    frame(&bytes, &later, &file);
    assert_eq!(content.fetch_start(&[]).unwrap().bytes_total, whole);
    frame(&bytes, &later, &file);
    let progress = content.fetch_start(&[]).unwrap();
    assert!(progress.done && progress.bytes_in == whole, "{progress:?}");
    content.cooked_texture("textures/far.png").unwrap();

    // IO-21 review F1: with a budget smaller than the package, no start content brings in only
    // what fits the budget, from the start of the data, and what is held never passes it.
    let chunk = u64::from(header.range_chunks().unwrap());
    assert!(whole > 3 * chunk, "the package spans more than the budget");
    let budget = 2 * chunk;
    let limits = RangedLimits {
        budget_bytes: budget,
        max_fetches: 1,
    };
    let (content, bytes, later) = open_within(&file, limits);
    let mut frames = 0;
    let progress = loop {
        let progress = content.fetch_start(&[]).unwrap();
        assert!(bytes.stats().bytes_fetched <= budget, "{:?}", bytes.stats());
        if progress.done {
            break progress;
        }
        frame(&bytes, &later, &file);
        frames += 1;
        assert!(frames < 8, "{progress:?}");
    };
    assert!(
        progress.bytes_total <= budget && progress.bytes_total > 0,
        "{progress:?}"
    );
    assert!(bytes.has(header.data_off, 1), "from the start of the data");
    assert_eq!(
        bytes.stats().evictions,
        0,
        "nothing fetched only to be dropped"
    );

    // A named start set larger than the budget is refused, naming the setting and the sizes.
    let (content, bytes, later) = open_within(
        &file,
        RangedLimits {
            budget_bytes: chunk,
            max_fetches: 8,
        },
    );
    let refused = loop {
        match content.fetch_start(&start) {
            Ok(progress) => assert!(!progress.done),
            Err(e) => break e.to_string(),
        }
        assert_ne!(frame(&bytes, &later, &file), 0, "{:?}", bytes.stats());
    };
    assert!(refused.contains("io.web_chunk_budget_mb"), "{refused}");
    assert!(refused.contains("MB"), "{refused}");

    // IO-20: a cook whose `cook.start_content` names the scene lays its closure out first, as
    // one run at the start of the data, and names it in the index as the start set.
    let cook_with = |settings: PipelineSettings, target: CookTarget, dir: &str| {
        let cooker = Cooker::with_settings(&project.0, &project.content(), settings).unwrap();
        let out = project.0.join(dir);
        let result = cooker.cook(&mut project.db(), &target, CookMode::Playtest, Some(&out));
        result.map(|report| {
            let file = std::fs::read(out.join(&target.name).join(crate::PACKAGE_FILE)).unwrap();
            (report, file)
        })
    };
    let (_, started) = cook_with(
        start_settings.clone(),
        CookTarget::web_client(),
        "out-start",
    )
    .unwrap();
    let (_, again) = cook_with(
        start_settings.clone(),
        CookTarget::web_client(),
        "out-again",
    )
    .unwrap();
    assert_eq!(started, again, "the start set cooks the same twice");
    assert_ne!(started, file, "the start set changes the layout");
    let reader = PackageReader::from_bytes("p", started.clone(), VerifyMode::Always).unwrap();
    let index_id = reader.lookup_path(DEPENDENCY_INDEX).unwrap();
    let start_index = DependencyIndex::decode(&reader.read_level(index_id, 0).unwrap()).unwrap();
    let mut closure = scene.clone();
    closure.sort();
    assert_eq!(
        start_index.start, closure,
        "the start set is the scene's closure"
    );
    assert_eq!(start_index.assets, index.assets);
    assert_eq!(
        DependencyIndex::decode(&start_index.encode()).unwrap(),
        start_index
    );
    // Every level of the start set ends before any level of anything else begins, the
    // index aside, which sits with the start set.
    let mut start_end = 0;
    let mut rest_start = u64::MAX;
    for path in index.assets.keys() {
        let id = reader.lookup_path(path).unwrap();
        for level in 0..reader.levels(id).unwrap().len() as u8 {
            let span = reader.level_span(id, level).unwrap();
            if closure.contains(&id) {
                start_end = start_end.max(span.end);
            } else {
                rest_start = rest_start.min(span.start);
            }
        }
    }
    let index_span = reader.level_span(index_id, 0).unwrap();
    assert!(start_end <= rest_start, "{start_end} > {rest_start}");
    assert!(index_span.end <= rest_start);

    // An empty start content fetches the cook's start set: the scene, not far.png.
    let (content, bytes, later) = open(&started);
    let mut frames = 0;
    let progress = loop {
        let progress = content.fetch_start(&[]).unwrap();
        if progress.done {
            break progress;
        }
        frame(&bytes, &later, &started);
        frames += 1;
        assert!(frames < 4, "{progress:?}");
    };
    let whole = started.len() as u64 - bytes.header().data_off;
    assert!(
        progress.bytes_total > 0 && progress.bytes_total < whole,
        "{progress:?}"
    );
    let far_id = reader.lookup_path("textures/far.png").unwrap();
    let far = reader
        .level_span(far_id, reader.levels(far_id).unwrap().len() as u8 - 1)
        .unwrap();
    assert!(
        !bytes.has(far.start, far.end - far.start),
        "far.png stays out"
    );
    content.scene("props/wall.gltf").unwrap();

    // Named start content wins over the cook's start set.
    let (content, bytes, later) = open(&started);
    let named = ["textures/far.png".to_string()];
    while !content.fetch_start(&named).unwrap().done {
        frame(&bytes, &later, &started);
    }
    assert!(bytes.has(far.start, far.end - far.start), "far.png came in");

    // A cooked start set larger than the budget is refused, naming the setting.
    let (content, bytes, later) = open_within(
        &started,
        RangedLimits {
            budget_bytes: chunk,
            max_fetches: 8,
        },
    );
    let refused = loop {
        match content.fetch_start(&[]) {
            Ok(progress) => assert!(!progress.done),
            Err(e) => break e.to_string(),
        }
        assert_ne!(frame(&bytes, &later, &started), 0, "{:?}", bytes.stats());
    };
    assert!(refused.contains("io.web_chunk_budget_mb"), "{refused}");
    assert!(refused.contains("cook.start_content"), "{refused}");

    // The pc-client package ignores the setting and keeps its bytes.
    let (_, plain) = cook_with(
        settings_without_start(&start_settings),
        CookTarget::pc_client(),
        "pc",
    )
    .unwrap();
    let (_, pc_started) =
        cook_with(start_settings.clone(), CookTarget::pc_client(), "pc-start").unwrap();
    assert_eq!(plain, pc_started);

    // A start path the cook does not have fails the cook, naming it.
    let gone = PipelineSettings {
        start_content: vec!["props/gone.gltf".into()],
        ..start_settings
    };
    let error = cook_with(gone, CookTarget::web_client(), "out-gone")
        .unwrap_err()
        .to_string();
    assert!(error.contains("props/gone.gltf"), "{error}");
}

#[cfg(mesh)]
fn settings_without_start(settings: &PipelineSettings) -> PipelineSettings {
    PipelineSettings {
        start_content: Vec::new(),
        ..settings.clone()
    }
}

/// IO-20: `cook.start_content` reads as sorted paths without repeats or blanks.
#[test]
fn start_content_reads_from_its_setting() {
    use euc_reflect::settings::{SettingValue, Values};
    let mut values = Values::default();
    values.set(
        "cook.start_content",
        SettingValue::Text(" levels/b.scene, levels/a.scene,,levels/b.scene ".into()),
    );
    assert_eq!(
        PipelineSettings::from_values(&values).start_content,
        vec!["levels/a.scene".to_string(), "levels/b.scene".to_string()]
    );
    assert!(PipelineSettings::default().start_content.is_empty());
}

/// A 32 x 32 quad sheet, 2 m across, bent in a gentle wave: 2,048 triangles that simplify.
#[cfg(mesh)]
fn wavy_sheet_glb() -> Vec<u8> {
    const N: u32 = 32;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    for j in 0..=N {
        for i in 0..=N {
            let (x, z) = (
                2.0 * i as f32 / N as f32 - 1.0,
                2.0 * j as f32 / N as f32 - 1.0,
            );
            positions.push([x, 0.1 * (3.0 * x).sin() * (2.0 * z).cos(), z]);
        }
    }
    let mut indices: Vec<u16> = Vec::new();
    for j in 0..N {
        for i in 0..N {
            let a = (j * (N + 1) + i) as u16;
            let b = a + 1;
            let c = a + (N + 1) as u16;
            let d = c + 1;
            indices.extend([a, c, b, b, c, d]);
        }
    }
    let mut bin: Vec<u8> = positions
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pos_len = bin.len();
    bin.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
    let idx_len = bin.len() - pos_len;
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{total}}}],
"bufferViews":[{{"buffer":0,"byteLength":{pos_len}}},{{"buffer":0,"byteOffset":{pos_len},"byteLength":{idx_len}}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":{count},"type":"VEC3","min":[-1,-0.1,-1],"max":[1,0.1,1]}},
{{"bufferView":1,"componentType":5123,"count":{icount},"type":"SCALAR"}}],
"meshes":[{{"name":"sheet","primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
"nodes":[{{"name":"sheet","mesh":0}}]}}"#,
        total = bin.len(),
        count = positions.len(),
        icount = indices.len(),
    );
    crate::make_glb(json.as_bytes(), &bin)
}

/// IO-26: a mesh whose `.meta` asks for LODs cooks a LOD set, which a release package stores
/// as one level a LOD, coarsest first; a scene read whole gets the finest mesh, and a level
/// streamer brings the finer LODs in up close and drops them far away. A mesh without the
/// option keeps its bytes and one level.
#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn meshes_with_lods_cook_into_levels_that_stream() {
    use crate::content::{Content, ContentSource};
    use euc_io::package::PackageReader;
    use euc_io::{LevelEvent, LevelStreamer, StreamSettings, StreamSource, StreamView};
    let cook = |name: &str, lods: Option<i64>| {
        let project = Project::new(name);
        project.write("props/sheet.glb", &wavy_sheet_glb());
        let settings: Vec<_> = lods
            .map(|n| ("lods", euc_reflect::settings::SettingValue::Int(n)))
            .into_iter()
            .collect();
        scene_meta(
            &project,
            "props/sheet.glb",
            Some(AssetId(0x0190_0000_0000_7000_8000_0000_0000_0026)),
            &settings,
        );
        let out = project.0.join("out");
        let report = project
            .cooker()
            .cook(
                &mut project.db(),
                &CookTarget::pc_client(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        let mesh = report
            .artifacts()
            .find(|a| a.type_id == types::MESH)
            .unwrap()
            .bytes
            .clone();
        (project, mesh, out.join("pc-client"))
    };
    let (_plain_project, plain, plain_dir) = cook("mesh-lods-none", None);
    let (_project, set, dir) = cook("mesh-lods-two", Some(2));
    assert!(!crate::is_mesh_lod_record(&plain));
    assert!(crate::is_mesh_lod_record(&set));
    // The set reads as the finest mesh, the one a cook without LODs makes.
    let finest = decode_cooked_mesh(&plain).unwrap();
    assert_eq!(decode_cooked_mesh(&set).unwrap(), finest);
    assert_eq!(finest.triangle_count(), 2048);
    let errors = crate::mesh_level_errors(&set).unwrap();
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(
        errors[0] >= errors[1] && errors[1] > 0.0 && errors[2] == 0.0,
        "{errors:?}"
    );

    // The package holds three levels, coarsest first, each a whole mesh.
    let reader = PackageReader::open(&dir.join(crate::PACKAGE_FILE), VerifyMode::Always).unwrap();
    let plain_reader =
        PackageReader::open(&plain_dir.join(crate::PACKAGE_FILE), VerifyMode::Always).unwrap();
    let id = AssetId::derive(
        AssetId(0x0190_0000_0000_7000_8000_0000_0000_0026),
        "mesh/sheet",
    );
    assert_eq!(plain_reader.levels(id).unwrap().len(), 1);
    assert_eq!(plain_reader.read_level(id, 0).unwrap(), plain);
    assert_eq!(reader.levels(id).unwrap().len(), 3);
    let triangles: Vec<usize> = (0..3)
        .map(|level| {
            decode_cooked_mesh(&reader.read_level(id, level).unwrap())
                .unwrap()
                .triangle_count()
        })
        .collect();
    assert!(
        triangles[0] < triangles[1] && triangles[1] < triangles[2] && triangles[2] == 2048,
        "{triangles:?}"
    );
    assert!(triangles[1] <= 1024 && triangles[0] <= 512, "{triangles:?}");

    // Read whole, the scene has the finest mesh; read for streaming, the coarsest and the
    // errors.
    let content = Content::open(ContentSource::at(&dir)).unwrap();
    assert_eq!(content.scene("props/sheet.glb").unwrap().meshes[0], finest);
    let streamed = content.streamed_scene_meshes("props/sheet.glb").unwrap();
    assert_eq!(streamed.len(), 1);
    assert_eq!(streamed[0].id, Some(id));
    assert_eq!(streamed[0].errors_m, errors);
    assert_eq!(streamed[0].coarsest.triangle_count(), triangles[0]);
    let plain_content = Content::open(ContentSource::at(&plain_dir)).unwrap();
    let plain_streamed = plain_content
        .streamed_scene_meshes("props/sheet.glb")
        .unwrap();
    assert_eq!(plain_streamed[0].levels(), 1);
    assert!(plain_streamed[0].asset([0.0; 3], 1.5, 1.0).is_none());

    // A streamer brings every LOD in up close and drops to the coarsest far away.
    let mut streamer = LevelStreamer::new(StreamSettings::default());
    streamer.set_view(StreamView::default());
    streamer
        .add(content.io(), streamed[0].asset([0.0; 3], 1.5, 1.0).unwrap())
        .unwrap();
    let mut levels: Vec<Vec<u8>> = Vec::new();
    let run = |streamer: &mut LevelStreamer, x: f64, levels: &mut Vec<Vec<u8>>| {
        streamer.set_sources(&[StreamSource::at([x, 0.0, 0.0])]);
        // Bounded by time, not a count of yields, as in the texture test above.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            streamer.tick(content.io());
            for event in streamer.drain_events() {
                match event {
                    LevelEvent::Ready { level, bytes, .. } => {
                        assert_eq!(usize::from(level), levels.len());
                        levels.push(bytes);
                    }
                    LevelEvent::Dropped { level, .. } => levels.truncate(usize::from(level)),
                    LevelEvent::Failed { error, .. } => panic!("{error}"),
                }
            }
            if streamer.stats().in_flight == 0 {
                return;
            }
            std::thread::yield_now();
        }
        panic!("reads did not finish");
    };
    run(&mut streamer, 100_000.0, &mut levels);
    assert_eq!(levels.len(), 1);
    run(&mut streamer, 2.0, &mut levels);
    assert_eq!(levels.len(), 3);
    assert_eq!(decode_cooked_mesh(levels.last().unwrap()).unwrap(), finest);
    run(&mut streamer, 100_000.0, &mut levels);
    assert_eq!(levels.len(), 1);

    // The two packages differ in build id.
    assert_ne!(reader.header().build_id, plain_reader.header().build_id);
}

/// TILE-05: a package cooked from a project holding a chunked tilemap carries the file as it
/// is, under its own type, with its path in the path table, so a range read of the path from
/// the package gives that range of the file, as from the folder.
#[test]
fn a_package_carries_tile_chunks() {
    use crate::content::{Content, ContentSource};
    use euc_io::{Deadline, IoPriority, IoRequest, IoSource, LoadingScope, StreamCategory};

    const MAP: &str = "maps/world.tilechunks";
    let project = Project::new("tile-chunks");
    // A header-shaped start, then bytes that do not repeat, long enough to span blocks.
    let mut bytes = b"MTCH".to_vec();
    bytes.extend((0..300_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
    project.write(MAP, &bytes);
    let mut db = project.db();
    let out = project.0.join("out");
    let report = project
        .cooker()
        .cook(
            &mut db,
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let record = db.get(db.by_path(MAP).expect("a record")).unwrap();
    assert_eq!(record.type_id, types::TILE_CHUNKS);
    assert_eq!(
        crate::cook::importer_for(MAP),
        Some((
            types::TILE_CHUNKS,
            "tilechunks",
            crate::TILE_CHUNKS_IMPORTER_VERSION
        ))
    );

    let folder = Content::open(ContentSource::Folder(project.content())).unwrap();
    let package = Content::open(ContentSource::at(out.join("editor"))).unwrap();
    assert!(package.is_cooked());
    let scope = LoadingScope::begin("test");
    for content in [&folder, &package] {
        assert!(content.exists(MAP));
        assert_eq!(content.read(MAP).unwrap(), bytes, "packed as it is");
        for (offset, len) in [
            (0u64, 32u64),
            (1000, 4096),
            (131_000, 70_000),
            (299_990, 14),
        ] {
            let read = content
                .io()
                .request(IoRequest {
                    source: IoSource::Path {
                        path: MAP.into(),
                        offset,
                        len: Some(len),
                    },
                    priority: IoPriority::Near,
                    deadline: Deadline::Asap,
                    category: StreamCategory::World,
                    tag: "tile.chunk".into(),
                })
                .wait(&scope)
                .unwrap();
            assert_eq!(
                read,
                bytes[offset as usize..(offset + len) as usize],
                "{offset}+{len}"
            );
        }
    }
}

/// UI-34: a package carries a cooked string table as it is, under its own type, and
/// `Content::read` gives it from the folder and the package alike. `euc_loc_tools`'
/// `a_cooked_table_loads_from_a_package` reads a real one back into the string tables, which
/// this crate cannot see.
#[test]
fn a_string_table_is_packed_as_it_is() {
    use crate::content::{Content, ContentSource};

    const TABLE: &str = "loc/en.mloc";
    let project = Project::new("loc-table");
    // Only the start is a table's: the cook does not read the file.
    let mut bytes = b"MLOC".to_vec();
    bytes.extend((0..100_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
    project.write(TABLE, &bytes);
    let mut db = project.db();
    let out = project.0.join("out");
    let report = project
        .cooker()
        .cook(
            &mut db,
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let record = db.get(db.by_path(TABLE).expect("a record")).unwrap();
    assert_eq!(record.type_id, types::LOC_TABLE);
    assert_eq!(
        crate::cook::importer_for(TABLE),
        Some((types::LOC_TABLE, "mloc", crate::LOC_TABLE_IMPORTER_VERSION))
    );
    for source in [
        ContentSource::Folder(project.content()),
        ContentSource::at(out.join("editor")),
    ] {
        let content = Content::open(source).unwrap();
        assert_eq!(content.read(TABLE).unwrap(), bytes, "packed as it is");
        assert!(content.sound(TABLE).is_err());
    }
}

/// The crate's scene cooked with these importer settings: the project, its key and its report.
#[cfg(mesh)]
fn lit_crate(
    name: &str,
    settings: &[(&str, euc_reflect::settings::SettingValue)],
) -> (Project, String, crate::CookReport) {
    let project = Project::new(name);
    project.write("props/crate.glb", &two_boxes());
    let id = AssetId(0x0190_0000_0000_7000_8000_0000_0000_0071);
    scene_meta(&project, "props/crate.glb", Some(id), settings);
    let cooker = project.cooker();
    let report = dev_cook(&project, &cooker);
    let key = cooker.source_key_hex(&project.db(), &CookTarget::editor(), "props/crate.glb");
    (project, key, report)
}

#[cfg(mesh)]
fn cooked_crate(report: &crate::CookReport) -> &crate::Artifact {
    report
        .artifacts()
        .find(|a| a.type_id == types::MESH)
        .unwrap()
}

/// LGT-71: a source that does not ask for lightmap UVs keeps its cache key and its mesh's bytes,
/// pinned before the setting came, and one that does keeps its collider's.
#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn a_mesh_without_the_setting_cooks_as_before() {
    use euc_reflect::settings::SettingValue;
    let (_a, key, report) = lit_crate("lightmap-uvs-off", &[]);
    assert_eq!(
        key,
        "22f1cc4b2d935e6ecb2a2b653da470566323fb56adb2e0efba7fa546025e11e8"
    );
    assert_eq!(
        cooked_crate(&report).hash.to_hex(),
        "b8ea433e1c0fb48cae22c31c84f28a6eef88432403be125fcb26e1bdb6136668"
    );
    let on = ("lightmap_uvs", SettingValue::Bool(true));
    let (_b, lit_key, lit) = lit_crate("lightmap-uvs-on", std::slice::from_ref(&on));
    assert_ne!(lit_key, key);
    let mesh = decode_cooked_mesh(&cooked_crate(&lit).bytes).unwrap();
    assert!(mesh.lightmap_resolution >= 16);
    assert_eq!(mesh.uv1.len(), mesh.positions.len());

    for mode in ["hull", "trimesh"] {
        let solid = ("collision", text(mode));
        let (_c, _, plain) = lit_crate("lightmap-uvs-solid", std::slice::from_ref(&solid));
        let (_d, _, lit) = lit_crate("lightmap-uvs-solid-on", &[solid, on.clone()]);
        assert_eq!(
            collider(&plain, "props/crate.glb").bytes,
            collider(&lit, "props/crate.glb").bytes,
            "{mode}"
        );
    }

    // A value it cannot read fails the cook and names the setting.
    let (_e, _, bad) = lit_crate("lightmap-uvs-bad", &[("lightmap_uvs", text("yes"))]);
    let error = bad.sources[0].error.as_ref().unwrap().to_string();
    assert!(error.contains("lightmap_uvs"), "{error}");
}

/// LGT-71: a scene read from a content folder has the lightmap UVs its cook lays out: each triangle,
/// found by its corners, has the same second UV set.
#[cfg(mesh)]
#[test]
#[cfg_attr(miri, ignore)]
fn a_loose_scene_has_the_uvs_of_its_cook() {
    use crate::content::{Content, ContentSource};
    use euc_reflect::settings::SettingValue;
    let on = ("lightmap_uvs", SettingValue::Int(8));
    let (project, _, report) = lit_crate("lightmap-uvs-loose", &[on]);
    let cooked = decode_cooked_mesh(&cooked_crate(&report).bytes).unwrap();
    let content = Content::open(ContentSource::at(project.content())).unwrap();
    let loose = content.scene("props/crate.glb").unwrap().meshes.remove(0);
    assert_eq!(loose.lightmap_resolution, cooked.lightmap_resolution);
    // The corners of each triangle with their UVs, the first corner the lowest: the cook may turn
    // a triangle round and puts the triangles in another order.
    let triangles = |mesh: &crate::MeshIr| {
        let mut all: Vec<[[u32; 5]; 3]> = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let mut corners = t.map(|i| {
                    let (p, uv) = (mesh.positions[i as usize], mesh.uv1[i as usize]);
                    [p[0], p[1], p[2], uv[0], uv[1]].map(|v| (v + 0.0).to_bits())
                });
                let low = (0..3).min_by_key(|k| corners[*k]).unwrap();
                corners.rotate_left(low);
                corners
            })
            .collect();
        all.sort_unstable();
        all
    };
    assert_eq!(triangles(&loose), triangles(&cooked));
}
