//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): a cell's HLOD
//! proxy mesh, read from its streamed payload. One test, so the counting allocator measures one
//! input at a time. `cargo test` runs a short smoke; the nightly `xtask fuzz` runs each target
//! for longer with a new seed.

use euc_asset_db::AssetId;
use euc_asset_pipeline::ir::Submesh;
use euc_asset_pipeline::{encode_cooked_mesh, encode_cooked_mesh_with, MeshIr};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{AllocProbe, Fuzzer, Target};
use euc_world::{CellId, HlodDesc};
use euc_world_render::{NoHlodAssets, ProxyMesh};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn desc() -> HlodDesc {
    HlodDesc {
        cell: CellId::new(1, 0, 0, 0).unwrap(),
        mesh: AssetId(7),
        source_count: 2,
        triangle_count: 2,
        error_m: 0.5,
        bounds_min: [0.0; 3],
        bounds_max: [1.0, 1.0, 0.0],
        materials: vec![AssetId::NONE, AssetId(3)],
        impostors: Vec::new(),
        atlas: AssetId::NONE,
        atlas_px: 0,
        emissive_scale: 0.0,
    }
}

fn quad(submeshes: Vec<Submesh>, normals: bool) -> MeshIr {
    let positions = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    MeshIr {
        name: "proxy".into(),
        normals: if normals {
            vec![[0.0, 0.0, 1.0]; positions.len()]
        } else {
            Vec::new()
        },
        positions,
        indices: vec![0, 1, 2, 0, 2, 3],
        submeshes,
        ..MeshIr::default()
    }
}

fn proxies() -> Vec<Vec<u8>> {
    let two = vec![
        Submesh {
            first_index: 0,
            index_count: 3,
            material: Some(0),
        },
        Submesh {
            first_index: 3,
            index_count: 3,
            material: Some(1),
        },
    ];
    vec![
        encode_cooked_mesh_with(&quad(Vec::new(), false), None).unwrap(),
        encode_cooked_mesh_with(&quad(two.clone(), true), None).unwrap(),
        encode_cooked_mesh(&quad(two, true)).unwrap(),
    ]
}

#[test]
fn fuzz_decoders() {
    let proxies = proxies();
    let desc = desc();
    for s in &proxies {
        ProxyMesh::decode(s, &desc, &NoHlodAssets).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        // No round trip: a proxy mesh is drawn, never written back; its bytes are the cooked
        // mesh's (`MSH2`), whose own writer is the asset pipeline's.
        .target(Target::new(
            "world_render_hlod_proxy",
            proxies,
            move |bytes| {
                if let Ok(mesh) = ProxyMesh::decode(bytes, &desc, &NoHlodAssets) {
                    // What the upload reads: every submesh's triangles.
                    for s in &mesh.submeshes {
                        let start = s.first_index as usize;
                        let tris = &mesh.indices[start..start + s.index_count as usize];
                        assert!(tris.iter().all(|i| (*i as usize) < mesh.vertices.len()));
                    }
                }
            },
        ))
        .run_or_panic();
}
