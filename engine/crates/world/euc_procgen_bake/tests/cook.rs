//! PROC-22: a bake runs in the ordinary cook, and every file it writes is recorded in the asset
//! database with the provenance of its bytes.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use euc_asset_db::{AssetDb, AssetId, ContentHash, DbSettings, Origin};
use euc_asset_pipeline::{
    AssetError, CookMode, CookReport, CookTarget, Cooker, GenerateReport, PipelineSettings,
};
use euc_procgen_bake::{
    BakeGenerator, BakeManifest, BakedElements, BakedSet, OverrideSet, Patch, PatchOp, BAKE_STEP,
    BAKE_STEP_VERSION, FIELD_TYPE, MANIFEST_FILE, NO_LICENCE,
};

const BAKE: &str = "world/test_zone.procbake.ron";
const GRAPH: &str = "world/test_zone.procgraph.ron";
const OVERRIDES: &str = "world/test_zone.procoverrides.ron";

struct Project(PathBuf);

impl Project {
    /// A project whose content holds the test graph and its bake file.
    fn new(name: &str) -> Self {
        let project = Self(scratch(name));
        project.write(GRAPH, graph().to_ron().expect("writes").as_bytes());
        project.write(BAKE, spec().to_ron().as_bytes());
        project
    }
    fn content(&self) -> PathBuf {
        self.0.join("content")
    }
    fn write(&self, path: &str, bytes: &[u8]) {
        let full = self.content().join(path);
        std::fs::create_dir_all(full.parent().expect("a folder")).expect("folder");
        std::fs::write(full, bytes).expect("writes");
    }
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.content().join(path)).ok()
    }
    fn cooker(&self) -> Cooker {
        let settings = PipelineSettings {
            local_parallelism: 2,
            ddc_local_max_gb: 1,
            ..PipelineSettings::default()
        };
        let mut cooker = Cooker::with_settings(&self.0, &self.content(), settings).expect("opens");
        cooker.add_generator(Box::new(BakeGenerator::new(Arc::new(registry()))));
        cooker
    }
    fn db(&self) -> AssetDb {
        AssetDb::open(&self.content(), DbSettings::default()).expect("opens")
    }
}

fn cook(cooker: &Cooker, db: &mut AssetDb) -> CookReport {
    cooker
        .cook(db, &CookTarget::editor(), CookMode::Development, None)
        .expect("cooks")
}

fn baked(path: &str) -> String {
    format!("world/{path}")
}

fn files() -> Vec<String> {
    [
        "height.procfield",
        "points.procset.ron",
        "trees.procset.ron",
        "roads.procset.ron",
        MANIFEST_FILE,
    ]
    .iter()
    .map(|f| baked(f))
    .collect()
}

fn only(report: &GenerateReport) -> &euc_asset_pipeline::GeneratedSource {
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.sources.len(), 1);
    &report.sources[0]
}

fn manifest(project: &Project) -> BakeManifest {
    let bytes = project.read(&baked(MANIFEST_FILE)).expect("a manifest");
    BakeManifest::from_ron(std::str::from_utf8(&bytes).expect("text")).expect("reads")
}

#[test]
fn a_cook_bakes_and_records_every_file() {
    let project = Project::new("cook_records");
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cook(&cooker, &mut db);
    let bake = only(&report.generated);
    assert_eq!(bake.source, BAKE);
    assert_eq!(bake.generator, "procgen.bake");
    assert_eq!(bake.files, files());
    assert_eq!(bake.written, files());
    assert_eq!(bake.recorded, files());

    let manifest = manifest(&project);
    for path in files() {
        let bytes = project.read(&path).expect("written");
        let record = db.get(db.by_path(&path).expect("a record")).expect("there");
        assert_eq!(record.provenance.entries.len(), 1, "{path}");
        let entry = &record.provenance.entries[0];
        assert_eq!(entry.produced, ContentHash::of(&bytes), "{path}");
        assert!(entry.approved_by.is_none(), "{path}: never approved here");
        assert_eq!(
            entry.licence, NO_LICENCE,
            "{path}: nobody recorded a licence"
        );
        let Origin::Procedural {
            graph,
            seed,
            graph_hash,
            node,
            step,
        } = &entry.origin
        else {
            panic!("{path}: {:?}", entry.origin);
        };
        assert_eq!(*graph, AssetId::from_path(GRAPH));
        assert_eq!(*seed, spec().seed);
        assert_eq!(graph_hash, &manifest.graph_hash);
        assert_eq!(graph_hash.len(), 64);
        assert_eq!(step, &format!("{BAKE_STEP}@{BAKE_STEP_VERSION}"));
        let file = path.trim_start_matches("world/");
        match manifest.output(file) {
            Some(output) => assert_eq!(node, &format!("{} {}", output.pin, output.node_type)),
            None => assert!(node.is_empty() && file == MANIFEST_FILE, "{path}"),
        }
        let expected_type = if path.ends_with(".procfield") {
            FIELD_TYPE
        } else {
            euc_asset_db::types::DATA
        };
        assert_eq!(record.type_id, expected_type, "{path}");
    }
    // The baked data files were cooked in the same cook; the field is no package's.
    assert!(report
        .sources
        .iter()
        .any(|s| s.path == baked("trees.procset.ron") && s.error.is_none()));
    assert!(!report
        .sources
        .iter()
        .any(|s| s.path == baked("height.procfield")));

    // Nothing changed: the bake is a cache hit, nothing is written or recorded.
    let again = cook(&cooker, &mut db);
    let bake = only(&again.generated);
    assert_eq!(bake.files, files());
    assert!(bake.written.is_empty(), "{:?}", bake.written);
    assert!(bake.recorded.is_empty(), "{:?}", bake.recorded);
    // The records are in the `.meta` files.
    let reopened = project.db();
    for path in files() {
        let id = reopened.by_path(&path).expect("a record");
        assert_eq!(reopened.get(id).expect("there").provenance.entries.len(), 1);
    }
}

#[test]
fn the_licence_follows_the_bake_file_and_the_graph() {
    let project = Project::new("cook_licence");
    let cooker = project.cooker();
    let mut db = project.db();
    for (path, licence) in [(BAKE, "CC0-1.0"), (GRAPH, "LicenseRef-Studio-Internal")] {
        let bytes = project.read(path).expect("there");
        db.record_write(
            euc_asset_db::NewAsset {
                path: path.into(),
                type_id: euc_asset_db::types::DATA.into(),
                ..Default::default()
            },
            ContentHash::of(&bytes),
            Origin::Human {
                user: euc_asset_db::UserId::new("u:alice"),
                tool: None,
            },
            licence,
        )
        .expect("records");
    }
    cook(&cooker, &mut db);
    let record = db
        .get(db.by_path(&baked("trees.procset.ron")).expect("a record"))
        .expect("there");
    assert_eq!(
        record.provenance.entries[0].licence,
        "(CC0-1.0) AND (LicenseRef-Studio-Internal)"
    );
}

#[test]
fn an_edited_override_file_rebakes_and_the_old_entries_stay() {
    let project = Project::new("cook_overrides");
    let cooker = project.cooker();
    let mut db = project.db();
    cook(&cooker, &mut db);
    let trees_path = baked("trees.procset.ron");
    let before = project.read(&trees_path).expect("baked");
    let set = BakedSet::from_ron(std::str::from_utf8(&before).expect("text")).expect("reads");
    let BakedElements::Placements(trees) = set.elements else {
        panic!("placements");
    };
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.upsert(Patch {
        pin: pin(PLACE, "placements"),
        element: trees[0].id,
        at: trees[0].pos,
        op: PatchOp::Delete,
    });
    project.write(OVERRIDES, overrides.to_ron().as_bytes());

    let report = cook(&cooker, &mut db);
    let bake = only(&report.generated);
    assert_eq!(bake.written, [trees_path.clone(), baked(MANIFEST_FILE)]);
    assert_eq!(bake.recorded, bake.written);
    let after = project.read(&trees_path).expect("baked");
    assert_ne!(before, after);
    let record = db
        .get(db.by_path(&trees_path).expect("a record"))
        .expect("there");
    let produced: Vec<ContentHash> = record
        .provenance
        .entries
        .iter()
        .map(|e| e.produced)
        .collect();
    assert_eq!(
        produced,
        [ContentHash::of(&before), ContentHash::of(&after)],
        "the old bytes' entry stays, oldest first"
    );
    // Outputs the patch did not touch keep their one entry.
    for untouched in [
        "height.procfield",
        "points.procset.ron",
        "roads.procset.ron",
    ] {
        let id = db.by_path(&baked(untouched)).expect("a record");
        assert_eq!(
            db.get(id).expect("there").provenance.entries.len(),
            1,
            "{untouched}"
        );
    }
    assert_eq!(manifest(&project).overrides.applied, 1);
}

fn assert_nothing_baked(project: &Project, folder: &str) {
    for file in [MANIFEST_FILE, "trees.procset.ron"] {
        assert!(
            project.read(&format!("{folder}/{file}")).is_none(),
            "{folder}/{file} was written"
        );
    }
}

#[test]
fn a_failed_bake_writes_nothing() {
    // A good bake beside one whose graph is missing.
    let project = Project::new("cook_failed");
    let mut lost = spec();
    lost.name = "lost".into();
    lost.graph = "world/missing.procgraph.ron".into();
    project.write("other/lost.procbake.ron", lost.to_ron().as_bytes());
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cook(&cooker, &mut db);
    assert_eq!(
        report.generated.errors.len(),
        1,
        "{:?}",
        report.generated.errors
    );
    assert!(
        report.generated.errors[0].starts_with("other/lost.procbake.ron: procgen.bake failed"),
        "{:?}",
        report.generated.errors
    );
    assert_nothing_baked(&project, "world");
    assert_nothing_baked(&project, "other");
    assert!(
        db.by_path(&baked(MANIFEST_FILE)).is_none(),
        "nothing recorded"
    );

    // A packaging cook is refused while a bake fails.
    let out = project.0.join("out");
    match cooker.cook(
        &mut db,
        &CookTarget::pc_client(),
        CookMode::Playtest,
        Some(&out),
    ) {
        Err(AssetError::Blocked(lines)) => {
            assert!(lines[0].contains("lost.procbake.ron"), "{lines:?}")
        }
        other => panic!("refused, got {other:?}"),
    }
    assert!(!Path::new(&out)
        .join("pc-client")
        .join("content.mpak")
        .exists());
}

#[test]
fn two_bakes_in_one_folder_are_refused() {
    let project = Project::new("cook_clash");
    let mut twin = spec();
    twin.name = "twin".into();
    project.write("world/twin.procbake.ron", twin.to_ron().as_bytes());
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cook(&cooker, &mut db);
    assert!(
        report
            .generated
            .errors
            .iter()
            .any(|e| e.contains(MANIFEST_FILE) && e.contains("also made by")),
        "{:?}",
        report.generated.errors
    );
    assert_nothing_baked(&project, "world");
}
