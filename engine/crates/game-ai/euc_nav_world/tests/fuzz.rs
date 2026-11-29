//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::sync::Arc;

use euc_memory::CountingAllocator;
use euc_nav::{AgentProfile, AreaId, NavLayer, NavMesh, NavPoly, NavTile, NavTileKey, TileParts};
use euc_nav_world::{NavCellData, NavCellLayout};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_world::{CellId, GridDesc};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// 16 leaf cells of 64 m, four 16 m tiles along each.
fn layout() -> NavCellLayout {
    NavCellLayout::new(GridDesc::new(64.0, 3, 4, 64.0).unwrap(), 16.0).unwrap()
}

/// A tile of one square polygon at `height` filling the tile at `(x, z)`, open on all sides.
fn square_tile(layout: &NavCellLayout, x: i32, z: i32, height: f32) -> NavTile {
    let key = NavTileKey {
        x,
        z,
        layer: NavLayer(0),
    };
    let size = layout.tile_size_m();
    NavTile::from_parts(TileParts {
        key: Some(key),
        origin: layout.tile_origin(key),
        agent: AgentProfile::default(),
        size_m: size,
        verts: vec![
            [0.0, height, 0.0],
            [0.0, height, size],
            [size, height, size],
            [size, height, 0.0],
        ],
        polys: vec![NavPoly {
            verts: [0, 1, 2, 3, 0, 0],
            neis: [0x8000, 0x8001, 0x8002, 0x8003, 0, 0],
            vert_count: 4,
            area: AreaId::WALKABLE,
        }],
        ..TileParts::default()
    })
    .unwrap()
}

fn payloads() -> Vec<Vec<u8>> {
    let layout = layout();
    vec![
        NavCellData {
            cell: CellId::new(0, 0, 0, 0).unwrap(),
            tiles: Vec::new(),
        }
        .encode(),
        NavCellData {
            cell: CellId::new(0, 9, 7, 0).unwrap(),
            tiles: vec![
                square_tile(&layout, 36, 28, 0.0),
                square_tile(&layout, 39, 31, 2.0),
            ],
        }
        .encode(),
    ]
}

#[test]
fn fuzz_decoders() {
    let seeds = payloads();
    for seed in &seeds {
        let data = NavCellData::decode(seed).unwrap();
        data.check(&layout()).unwrap();
    }
    let layout = layout();
    Fuzzer::new(Some(PROBE))
        .target(Target::new("nav_world_cell", seeds, move |bytes| {
            round_trip(bytes, NavCellData::decode, NavCellData::encode);
            // What the payload kind does next: checks the tiles against the layout and puts
            // those that pass into the mesh.
            if let Ok(data) = NavCellData::decode(bytes)
                && data.check(&layout).is_ok()
            {
                let mut mesh = NavMesh::new();
                for tile in data.tiles {
                    let _ = mesh.add_tile(Arc::new(tile));
                }
            }
        }))
        .run_or_panic();
}
