//! `bench_rebase` (REND-33): what a move of the origin costs. Since REND-34 the GPU reads a
//! compact static instance's record in place against its cell's entry, so a move writes one
//! 32-byte entry per static cell and the full instances again, and nothing per compact instance;
//! the GPU's part is the copy of those bytes. The benchmark times `GpuScene::rebase` and the
//! upload that follows it on the CPU, for `CELLS` cells holding `COMPACT` compact instances and
//! `FULL` full ones, and records the bytes uploaded. Run it by hand optimised:
//! `cargo test --release -p euc_renderer --test bench_rebase -- --ignored --nocapture`.

use euc_math::{CellFrame, DVec3, Vec3, WorldPos};
use euc_renderer::{GpuScene, InstanceDesc, MeshData, FULL_INSTANCE_BYTES, STATIC_CELL_STRIDE};
use euc_rhi::Device;

const FAR: f64 = 100_000.0;
const CELL_M: f64 = 128.0;
/// A 64 by 64 grid of streaming cells: 8 km on a side.
const GRID: u32 = 64;
const CELLS: u32 = GRID * GRID;
const PER_CELL: u32 = 64;
const COMPACT: u32 = CELLS * PER_CELL;
/// Moving things: characters, vehicles, props in the full layout.
const FULL: u32 = 16_384;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The scene: `CELLS` cells of `PER_CELL` compact instances each, and `full` full instances,
/// uploaded once.
fn scene(device: &Device, full: u32) -> GpuScene {
    let mut scene = GpuScene::new(device, COMPACT + full).expect("scene");
    let mesh = scene
        .meshes_mut()
        .upload(device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    for cx in 0..GRID {
        for cz in 0..GRID {
            let corner = at(
                FAR + f64::from(cx) * CELL_M,
                40.0,
                FAR + f64::from(cz) * CELL_M,
            );
            let cell = scene
                .add_static_cell(CellFrame::new(corner, CELL_M).unwrap())
                .unwrap();
            for i in 0..PER_CELL {
                let (u, v) = (f64::from(i % 8) * 16.0 + 3.0, f64::from(i / 8) * 16.0 + 5.0);
                let desc = InstanceDesc {
                    scale: Vec3::new(2.0, 2.0, 2.0),
                    ..InstanceDesc::new(geometry, at(corner.0.x + u, 41.0, corner.0.z + v))
                };
                scene.spawn_static(cell, desc).unwrap();
            }
        }
    }
    for i in 0..full {
        let p = at(
            FAR + f64::from(i % 128) * 60.0,
            42.0,
            FAR + f64::from(i / 128) * 60.0,
        );
        scene.spawn(InstanceDesc::new(geometry, p)).unwrap();
    }
    assert_eq!(scene.compact_len(), COMPACT);
    scene.upload(device).expect("upload");
    scene
}

/// Times moves of the origin back and forth between two grid points 1 km apart, and records
/// the bytes each uploads, under `name` and `name_bytes`.
fn rebase(name: &str, full: u32) {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut scene = scene(&device, full);
    let origins = [
        at(FAR + 4_000.0, 0.0, FAR + 4_000.0),
        at(FAR + 5_000.0, 0.0, FAR + 4_000.0),
    ];
    let mut turn = 0usize;
    let mut bytes = Vec::new();
    euc_verify_harness::bench::measure(name, || {
        turn += 1;
        scene.rebase(origins[turn % 2]);
        let stats = scene.upload(&device).expect("upload");
        bytes.push(stats.uploaded_bytes as f64);
    });
    let expected = u64::from(CELLS) * STATIC_CELL_STRIDE + u64::from(full) * FULL_INSTANCE_BYTES;
    assert!(
        bytes.iter().all(|b| *b == expected as f64),
        "a move uploads one entry per cell and the full instances' data: {expected} B"
    );
    euc_verify_harness::bench::record(&format!("{name}_bytes"), "B", &bytes);
    println!(
        "{CELLS} cells, {COMPACT} compact and {full} full instances: {expected} bytes a move, \
         none of them for a compact instance"
    );
}

/// The row: 4,096 cells of compact instances and 16,384 full ones.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_rebase() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    rebase("euc_renderer::bench_rebase", FULL);
}

/// The cells alone: what a world of static instances pays for a move.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_rebase_cells() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    rebase("euc_renderer::bench_rebase_cells", 0);
}
