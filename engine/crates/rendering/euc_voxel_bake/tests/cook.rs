//! VOX-06: a voxel bake runs in the ordinary cook as a source generator, writes its baked file
//! beside the bake file only when its bytes change, records each version with its provenance,
//! and the file loads as live chunks with nothing to rebuild.

mod common;

use std::path::PathBuf;

use common::*;
use euc_asset_db::{AssetDb, AssetId, ContentHash, DbSettings, NewAsset, Origin, UserId};
use euc_asset_pipeline::{Cooker, GenerateReport, GeneratedSource, PipelineSettings};
use euc_voxel::{BakedVoxels, ChunkCoord, ChunkMeshing, EditOp, EditShape, VoxelEdit};
use euc_voxel_bake::{
    HeightSource, VoxelBakeGenerator, VoxelBakeSpec, BAKED_TYPE, BAKE_STEP, BAKE_STEP_VERSION,
    GENERATOR_NAME, NO_LICENCE,
};

const BAKE: &str = "maps/field.voxbake.ron";
const BAKED: &str = "maps/field.voxbaked";

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let project = Self(scratch(name));
        for (path, bytes) in files(0) {
            project.write(&path, &bytes);
        }
        let mut spec = VoxelBakeSpec::new("field", COLOUR, HeightSource::Alpha { height: 2 });
        spec.chunk_size = 16;
        project.write(BAKE, spec.to_ron().as_bytes());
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
        cooker.add_generator(Box::new(VoxelBakeGenerator::new()));
        cooker
    }
    fn db(&self) -> AssetDb {
        AssetDb::open(&self.content(), DbSettings::default()).expect("opens")
    }
}

fn only(report: &GenerateReport) -> &GeneratedSource {
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.sources.len(), 1);
    &report.sources[0]
}

#[test]
fn a_cook_bakes_and_records_the_file() {
    let project = Project::new("records");
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cooker.generate_sources(&mut db).expect("generates");
    let bake = only(&report);
    assert_eq!(bake.source, BAKE);
    assert_eq!(bake.generator, GENERATOR_NAME);
    assert_eq!(bake.files, [BAKED]);
    assert_eq!(bake.written, [BAKED]);
    assert_eq!(bake.recorded, [BAKED]);

    let bytes = project.read(BAKED).expect("written");
    let record = db.get(db.by_path(BAKED).expect("a record")).expect("there");
    assert_eq!(record.type_id, BAKED_TYPE);
    assert_eq!(record.provenance.entries.len(), 1);
    let entry = &record.provenance.entries[0];
    assert_eq!(entry.produced, ContentHash::of(&bytes));
    assert!(entry.approved_by.is_none(), "never approved here");
    assert_eq!(entry.licence, NO_LICENCE);
    let Origin::Procedural {
        graph,
        seed,
        graph_hash,
        node,
        step,
    } = &entry.origin
    else {
        panic!("{:?}", entry.origin);
    };
    assert_eq!(*graph, AssetId::from_path(BAKE));
    assert_eq!(*seed, 0);
    assert_eq!(graph_hash.len(), 64);
    assert!(node.is_empty());
    assert_eq!(step, &format!("{BAKE_STEP}@{BAKE_STEP_VERSION}"));
}

#[test]
fn an_unchanged_cook_writes_nothing() {
    let project = Project::new("unchanged");
    let cooker = project.cooker();
    let mut db = project.db();
    cooker.generate_sources(&mut db).expect("generates");
    let again = cooker.generate_sources(&mut db).expect("generates");
    let bake = only(&again);
    assert_eq!(bake.files, [BAKED]);
    assert!(bake.written.is_empty(), "{:?}", bake.written);
    assert!(bake.recorded.is_empty(), "{:?}", bake.recorded);
}

#[test]
fn a_changed_image_rebakes_in_the_next_cook() {
    let project = Project::new("changed");
    let cooker = project.cooker();
    let mut db = project.db();
    cooker.generate_sources(&mut db).expect("generates");
    let before = project.read(BAKED).expect("written");
    project.write(COLOUR, &png(W, H, &colour_rgba(7)));
    let again = cooker.generate_sources(&mut db).expect("generates");
    assert_eq!(only(&again).written, [BAKED]);
    let after = project.read(BAKED).expect("written");
    assert_ne!(before, after);
    let record = db.get(db.by_path(BAKED).expect("a record")).expect("there");
    assert_eq!(
        record.provenance.entries.len(),
        2,
        "each version is recorded"
    );
}

#[test]
fn the_licence_follows_the_bake_file_and_its_image() {
    let project = Project::new("licence");
    let cooker = project.cooker();
    let mut db = project.db();
    for (path, licence) in [(BAKE, "CC0-1.0"), (COLOUR, "LicenseRef-Studio-Internal")] {
        let bytes = project.read(path).expect("there");
        db.record_write(
            NewAsset {
                path: path.into(),
                type_id: euc_asset_db::types::DATA.into(),
                ..Default::default()
            },
            ContentHash::of(&bytes),
            Origin::Human {
                user: UserId::new("u:alice"),
                tool: None,
            },
            licence,
        )
        .expect("records");
    }
    cooker.generate_sources(&mut db).expect("generates");
    let record = db.get(db.by_path(BAKED).expect("a record")).expect("there");
    assert_eq!(
        record.provenance.entries[0].licence,
        "(CC0-1.0) AND (LicenseRef-Studio-Internal)"
    );
}

#[test]
fn a_broken_bake_file_writes_nothing() {
    let project = Project::new("broken");
    project.write(BAKE, b"(name: \"field\")");
    let cooker = project.cooker();
    let mut db = project.db();
    let report = cooker.generate_sources(&mut db).expect("reports");
    assert!(report.sources.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert!(report.errors[0].contains(BAKE), "{:?}", report.errors);
    assert!(project.read(BAKED).is_none());
}

#[test]
fn a_baked_file_loads_and_edits() {
    let project = Project::new("loads");
    let cooker = project.cooker();
    let mut db = project.db();
    cooker.generate_sources(&mut db).expect("generates");
    let baked = BakedVoxels::decode(&project.read(BAKED).expect("written")).expect("decodes");
    let mut chunks = baked.chunks().expect("chunks");
    assert_eq!(chunks.dirty_count(), 0, "loading meshes nothing");
    assert_eq!(chunks.chunk_counts(), [5, 3]);
    assert_eq!(baked.chunks.len(), 15);
    assert!(
        baked.chunks.iter().any(|c| c.meshes.len() == 3),
        "two levels"
    );

    // An edit dirties its chunk; rebuilding it writes into the baked atlas.
    let lods = baked.lod_atlas(&chunks).expect("lod atlas");
    let mut atlas = baked.atlas.clone();
    chunks.apply(&VoxelEdit {
        shape: EditShape::Rect { rect: [2, 2, 3, 3] },
        op: EditOp::Paint([1, 2, 3, 255]),
    });
    assert_eq!(chunks.dirty_count(), 1);
    let rebuilt = chunks
        .rebuild_lods(4096, None, &mut atlas, &lods, &baked.params)
        .expect("rebuilds");
    assert_eq!(rebuilt.painted, [ChunkCoord::new(0, 0)]);
    let [x, y, _, _] = baked.atlas.rects[0];
    assert_eq!(atlas.texels([x + 3, y + 3, 1, 1]), [1, 2, 3, 255]);
}

/// APIPE-49: a package cooked from a project with a bake file carries the baked file's bytes
/// unchanged, under its own type, and `euc_voxel` loads it from the package as from the folder.
#[test]
fn a_package_carries_the_baked_file() {
    use euc_asset_pipeline::{Content, ContentSource};
    use euc_asset_pipeline::{CookMode, CookTarget, PACKAGE_FILE};

    let project = Project::new("package");
    let cooker = project.cooker();
    let mut db = project.db();
    let out = project.0.join("out");
    let report = cooker
        .cook(
            &mut db,
            &CookTarget::pc_client(),
            CookMode::Playtest,
            Some(&out),
        )
        .expect("cooks");
    assert!(report.errors().is_empty(), "{:?}", report.errors());
    let baked = project.read(BAKED).expect("the cook baked it");
    let record = db.get(db.by_path(BAKED).expect("a record")).expect("there");
    assert_eq!(record.type_id, BAKED_TYPE);
    assert_eq!(record.type_id, euc_asset_db::types::VOXEL_BAKED);

    let package = Content::open(ContentSource::Package(
        out.join("pc-client").join(PACKAGE_FILE),
    ))
    .expect("opens");
    assert!(package.is_cooked());
    assert!(package.exists(BAKED));
    assert_eq!(
        package.read(BAKED).expect("packed"),
        baked,
        "bytes unchanged"
    );

    let folder = Content::open(ContentSource::Folder(project.content())).expect("opens");
    let from_package = BakedVoxels::load(&package, BAKED).expect("loads from the package");
    let from_folder = BakedVoxels::load(&folder, BAKED).expect("loads from the folder");
    assert_eq!(from_package, from_folder);
    assert_eq!(from_package, BakedVoxels::decode(&baked).expect("decodes"));
    assert!(from_package.chunks().expect("chunks").chunks().count() > 0);

    // A path the package does not hold is a content error naming it.
    let err = BakedVoxels::load(&package, "maps/missing.voxbaked").unwrap_err();
    assert!(
        matches!(&err, euc_voxel::VoxelError::Content(why) if why.contains("maps/missing.voxbaked")),
        "{err}"
    );
}
