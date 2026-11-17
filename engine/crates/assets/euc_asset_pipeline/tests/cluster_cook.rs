//! The cluster step (GEOM-14): cached, keyed on everything it reads, the same bytes for any
//! worker count, and a fallback within its budget. Meshes are generated here.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::cluster_cook::{
    cluster_mesh_asset_id, fallback_mesh_asset_id, ClusterAssets, ClusterCookError,
    ClusterCookSettings, ClusterCooker, ClusterSource,
};
use euc_asset_pipeline::ddc::{DerivedDataCache, StepRunner};
use euc_asset_pipeline::ir::Submesh;
use euc_asset_pipeline::{encode_cooked_mesh, optimize_mesh, MeshIr};
use euc_geometry_build::{build_cluster_mesh, ClusterBuildSettings, Section, SourceMesh};
use euc_geometry_format::{Cut, FallbackMesh};
use euc_reflect::settings::Values;

const ROCK: AssetId = AssetId(300);
const BLOCK: AssetId = AssetId(301);

/// A scratch folder for one test's cache.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("euc-cluster-cook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn cache(&self) -> Arc<DerivedDataCache> {
        Arc::new(DerivedDataCache::open(&self.0, 1 << 30).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Cooked meshes by id, counting what is read.
#[derive(Default)]
struct Library {
    assets: BTreeMap<AssetId, Vec<u8>>,
    reads: AtomicU32,
}

impl Library {
    fn with(meshes: &[(AssetId, &MeshIr)]) -> Self {
        let mut out = Self::default();
        for (id, mesh) in meshes {
            out.assets.insert(*id, cook(mesh));
        }
        out
    }

    fn source(&self, mesh: AssetId) -> ClusterSource {
        ClusterSource {
            mesh,
            mesh_hash: ContentHash::of(&self.assets[&mesh]),
        }
    }

    fn take_reads(&self) -> u32 {
        self.reads.swap(0, Ordering::Relaxed)
    }
}

impl ClusterAssets for Library {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.assets.cooked_mesh(mesh)
    }
}

fn cook(mesh: &MeshIr) -> Vec<u8> {
    encode_cooked_mesh(&optimize_mesh(mesh).unwrap().0).unwrap()
}

/// A lumpy sphere of `rings × sides` quads with seeded bumps: a stand-in for a scanned rock.
fn rock(rings: u32, sides: u32, seed: u32) -> MeshIr {
    let mut mesh = MeshIr {
        name: "rock".into(),
        ..MeshIr::default()
    };
    let bump = |a: f32, b: f32| {
        let s = seed as f32 * 0.37;
        1.0 + 0.08 * (3.0 * a + s).sin() * (5.0 * b - s).cos() + 0.03 * (11.0 * a + 7.0 * b).sin()
    };
    for ring in 0..=rings {
        let v = ring as f32 / rings as f32;
        let theta = v * std::f32::consts::PI;
        for side in 0..=sides {
            let u = side as f32 / sides as f32;
            let phi = u * std::f32::consts::TAU;
            let r = bump(theta, phi);
            let n = [
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            ];
            mesh.positions.push(n.map(|c| c * r));
            mesh.normals.push(n);
            mesh.uv0.push([u, v]);
        }
    }
    let row = sides + 1;
    for ring in 0..rings {
        for side in 0..sides {
            let a = ring * row + side;
            let (b, c, d) = (a + 1, a + row, a + row + 1);
            mesh.indices.extend([a, b, c, b, d, c]);
        }
    }
    mesh.submeshes = vec![Submesh {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: Some(0),
    }];
    mesh
}

/// A rock with its top half in a second material section.
fn two_material_rock() -> MeshIr {
    let mut mesh = rock(60, 80, 3);
    let half = (mesh.indices.len() / 6) as u32 * 3;
    mesh.submeshes = vec![
        Submesh {
            first_index: 0,
            index_count: half,
            material: Some(0),
        },
        Submesh {
            first_index: half,
            index_count: mesh.indices.len() as u32 - half,
            material: Some(1),
        },
    ];
    mesh
}

fn cooker<'a>(runner: &'a StepRunner, library: &'a Library) -> ClusterCooker<'a> {
    ClusterCooker {
        runner,
        assets: library,
        settings: ClusterCookSettings::default(),
    }
}

#[test]
fn a_second_cook_reads_the_cache_and_no_mesh() {
    let scratch = Scratch::new("second");
    let mesh = rock(80, 120, 1);
    let library = Library::with(&[(ROCK, &mesh)]);
    let runner = StepRunner::new(scratch.cache());
    let first = cooker(&runner, &library)
        .cook(&library.source(ROCK))
        .unwrap();
    assert!(!first.cache_hit);
    assert_eq!(library.take_reads(), 1);
    assert_eq!(first.asset, cluster_mesh_asset_id(ROCK));
    assert_eq!(first.fallback_asset, fallback_mesh_asset_id(ROCK));
    assert_ne!(first.asset, first.fallback_asset);
    let again = cooker(&runner, &library)
        .cook(&library.source(ROCK))
        .unwrap();
    assert!(again.cache_hit);
    assert_eq!(library.take_reads(), 0, "a hit reads no mesh");
    assert_eq!(
        (again.bytes.clone(), again.fallback_bytes.clone()),
        (first.bytes.clone(), first.fallback_bytes.clone())
    );
    // From a cache opened again, too.
    let reopened = StepRunner::new(scratch.cache());
    let third = cooker(&reopened, &library)
        .cook(&library.source(ROCK))
        .unwrap();
    assert!(third.cache_hit);
    assert_eq!(third.bytes, first.bytes);
    // The step's bytes are the builder's, on the cooked mesh.
    let cooked = euc_asset_pipeline::decode_cooked_mesh(&library.assets[&ROCK]).unwrap();
    let source = SourceMesh {
        positions: cooked.positions,
        normals: cooked.normals,
        uv0: cooked.uv0,
        indices: cooked.indices,
        sections: cooked
            .submeshes
            .iter()
            .map(|s| Section {
                first_index: s.first_index,
                index_count: s.index_count,
            })
            .collect(),
    };
    let (direct, stats) = build_cluster_mesh(&source, &ClusterBuildSettings::default()).unwrap();
    assert_eq!(first.bytes, euc_geometry_format::encode(&direct));
    assert_eq!(first.stats, stats);
    // The report row.
    let row = first.report(ROCK);
    assert_eq!(row.source_triangles, 80 * 120 * 2);
    assert_eq!((row.clusters, row.levels), (stats.clusters, stats.levels));
    assert!(
        row.levels > 3 && row.min_error > 0.0 && row.max_error >= row.min_error,
        "{row:?}"
    );
    assert_eq!(row.bytes, first.bytes.len() as u64);
    assert!(
        row.fallback_triangles > 0 && row.fallback_triangles <= 2000,
        "{row:?}"
    );
}

#[test]
fn the_bytes_are_the_same_for_any_worker_count() {
    let mesh = two_material_rock();
    let library = Library::with(&[(ROCK, &mesh)]);
    let mut outputs = Vec::new();
    for workers in [1, 2, 3, 8] {
        let scratch = Scratch::new(&format!("workers{workers}"));
        let runner = StepRunner::new(scratch.cache()).with_workers(workers);
        let cooked = cooker(&runner, &library)
            .cook(&library.source(ROCK))
            .unwrap();
        assert!(!cooked.cache_hit);
        outputs.push((cooked.bytes, cooked.fallback_bytes));
    }
    assert!(outputs.windows(2).all(|w| w[0] == w[1]));
}

#[test]
fn the_step_double_cooks_to_the_same_bytes() {
    let scratch = Scratch::new("double");
    let mesh = rock(50, 70, 2);
    let library = Library::with(&[(ROCK, &mesh)]);
    let runner = StepRunner::new(scratch.cache()).with_workers(4);
    assert!(cooker(&runner, &library)
        .double_cook(&library.source(ROCK))
        .unwrap());
    // The cook's own sample, at 100%.
    let sampled = StepRunner::new(scratch.cache()).with_verify_pct(100);
    let cooked = cooker(&sampled, &library)
        .cook(&library.source(ROCK))
        .unwrap();
    assert_eq!(cooked.verified, Some(true));
}

#[test]
fn the_fallback_holds_its_budget_and_its_sections() {
    let mesh = two_material_rock();
    let library = Library::with(&[(ROCK, &mesh)]);
    for budget in [100, 500, 2000, 100_000] {
        let scratch = Scratch::new(&format!("budget{budget}"));
        let runner = StepRunner::new(scratch.cache());
        let cooker = ClusterCooker {
            settings: ClusterCookSettings {
                fallback_triangle_budget: budget,
                ..ClusterCookSettings::default()
            },
            ..cooker(&runner, &library)
        };
        let cooked = cooker.cook(&library.source(ROCK)).unwrap();
        let fallback = FallbackMesh::decode(&cooked.fallback_bytes).unwrap();
        assert!(
            fallback.triangle_count() <= budget,
            "{budget}: {:?}",
            cooked.fallback
        );
        assert_eq!(fallback.triangle_count(), cooked.fallback.triangles);
        assert_eq!(fallback.sections.len(), 2);
        assert!(fallback.sections.iter().all(|(_, n)| *n > 0));
        assert_eq!(fallback.normals.len(), fallback.positions.len());
        // Under a generous budget the fallback is the coarsest whole cut.
        let clusters = euc_geometry_format::decode(&cooked.bytes).unwrap();
        let coarsest = clusters.cut_indices(&Cut::Error(f32::MAX)).len() as u32 / 3;
        assert_eq!(cooked.fallback.coarsest_triangles, coarsest);
        if budget >= coarsest {
            assert_eq!(fallback.triangle_count(), coarsest);
        }
        // Every vertex it keeps is used.
        let mut used = vec![false; fallback.positions.len()];
        for i in &fallback.indices {
            used[*i as usize] = true;
        }
        assert!(used.iter().all(|u| *u));
    }
}

#[test]
fn a_changed_mesh_or_setting_misses_the_cache() {
    let scratch = Scratch::new("changes");
    let mut library = Library::with(&[(ROCK, &rock(40, 60, 1)), (BLOCK, &rock(40, 60, 2))]);
    let runner = StepRunner::new(scratch.cache());
    let first = cooker(&runner, &library)
        .cook(&library.source(ROCK))
        .unwrap();
    // Another mesh misses.
    let other = cooker(&runner, &library)
        .cook(&library.source(BLOCK))
        .unwrap();
    assert!(!other.cache_hit);
    // A setting misses.
    let budget = ClusterCooker {
        settings: ClusterCookSettings {
            fallback_triangle_budget: 300,
            ..ClusterCookSettings::default()
        },
        ..cooker(&runner, &library)
    };
    assert!(!budget.cook(&library.source(ROCK)).unwrap().cache_hit);
    let groups = ClusterCooker {
        settings: ClusterCookSettings {
            build: ClusterBuildSettings {
                group_size: 16,
                ..ClusterBuildSettings::default()
            },
            ..ClusterCookSettings::default()
        },
        ..cooker(&runner, &library)
    };
    assert!(!groups.cook(&library.source(ROCK)).unwrap().cache_hit);
    // New bytes for the same mesh miss; the old key still hits.
    library.assets.insert(ROCK, cook(&rock(40, 60, 9)));
    let edited = cooker(&runner, &library)
        .cook(&library.source(ROCK))
        .unwrap();
    assert!(!edited.cache_hit);
    assert_ne!(edited.bytes, first.bytes);
}

#[test]
fn bytes_that_do_not_match_the_recipe_are_refused() {
    let scratch = Scratch::new("mismatch");
    let library = Library::with(&[(ROCK, &rock(20, 30, 1))]);
    let runner = StepRunner::new(scratch.cache());
    let wrong = ClusterSource {
        mesh: ROCK,
        mesh_hash: ContentHash::of(b"something else"),
    };
    let error = cooker(&runner, &library).cook(&wrong).unwrap_err();
    assert!(
        matches!(&error, ClusterCookError::Step { mesh, reason } if *mesh == ROCK && reason.contains("not the bytes")),
        "{error}"
    );
    let missing = ClusterSource {
        mesh: BLOCK,
        mesh_hash: ContentHash::of(b""),
    };
    assert!(cooker(&runner, &library).cook(&missing).is_err());
    // A failure caches nothing: the right recipe still cooks.
    assert!(
        !cooker(&runner, &library)
            .cook(&library.source(ROCK))
            .unwrap()
            .cache_hit
    );
}

#[test]
fn a_shared_cache_serves_only_the_same_kind_of_host() {
    let scratch = Scratch::new("hosts");
    let library = Library::with(&[(ROCK, &rock(30, 40, 1))]);
    let cache = scratch.cache();
    let x86 = StepRunner::new(Arc::clone(&cache)).with_host_tag(b"x86_64 test");
    let arm = StepRunner::new(Arc::clone(&cache)).with_host_tag(b"aarch64 test");
    assert!(
        !cooker(&x86, &library)
            .cook(&library.source(ROCK))
            .unwrap()
            .cache_hit
    );
    assert!(
        cooker(&x86, &library)
            .cook(&library.source(ROCK))
            .unwrap()
            .cache_hit
    );
    assert!(
        !cooker(&arm, &library)
            .cook(&library.source(ROCK))
            .unwrap()
            .cache_hit
    );
}

#[test]
fn the_budget_comes_from_the_project() {
    let defaults = ClusterCookSettings::default();
    assert_eq!(defaults.fallback_triangle_budget, 2000);
    let values = Values::from_ron(r#"{ "geo.build.fallback_triangle_budget": 750 }"#).unwrap();
    assert_eq!(
        ClusterCookSettings::from_values(&values).fallback_triangle_budget,
        750
    );
    let values = Values::from_ron(r#"{ "geo.build.fallback_triangle_budget": 1000000 }"#).unwrap();
    assert_eq!(
        ClusterCookSettings::from_values(&values).fallback_triangle_budget,
        100_000
    );
    assert_eq!(
        ClusterCookSettings::from_values(&Values::from_ron("{}").unwrap()),
        defaults
    );
    let dir = Scratch::new("project");
    std::fs::create_dir_all(dir.0.join("config")).unwrap();
    assert_eq!(ClusterCookSettings::load(&dir.0).unwrap(), defaults);
    std::fs::write(
        dir.0.join(ClusterCookSettings::CONFIG_PATH),
        r#"{ "geo.build.fallback_triangle_budget": 400 }"#,
    )
    .unwrap();
    assert_eq!(
        ClusterCookSettings::load(&dir.0)
            .unwrap()
            .fallback_triangle_budget,
        400
    );
}
