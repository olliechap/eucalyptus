//! The voxel seeds of the `client_rpc` fuzz target in `engine/fuzz` (VOX-08d): one message of
//! each server-to-client voxel RPC, decoded with the voxel registry (`common/fixture.rs`, which
//! the fuzz crate compiles by path). A seed's first byte is the target's flags: bit 0 says the
//! message came on the events channel, bit 1 picks the voxel registry. Each seed is checked
//! against the entry the target calls, and the checked-in files must match what this file
//! writes today. `EUC_FUZZ_BLESS=1` rewrites them; a plain run never writes into the repository.

#[path = "common/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};

use euc_replication::{fuzz, NetEntity, ReplicationRegistry, Rpc};
use euc_transport::{BitWriter, NetCodec};
use euc_voxel_data::{EditOp, EditShape, VoxelEdit};
use euc_voxel_net::{NetEdits, NetPage, VoxelEditBatch, VoxelRegionPage};

const ON_EVENTS: u8 = 1;
/// The flag that picks the voxel registry in the `client_rpc` target.
const VOXEL: u8 = 2;

fn seed_dir(target: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fuzz/seeds")
        .join(target)
}

/// Checks (or, under `EUC_FUZZ_BLESS`, writes) one target's seeds.
fn check_seeds(target: &str, seeds: &[(&str, Vec<u8>)]) {
    let dir = seed_dir(target);
    let bless = std::env::var_os("EUC_FUZZ_BLESS").is_some();
    for (name, bytes) in seeds {
        let path = dir.join(name);
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        let on_disk = std::fs::read(&path)
            .unwrap_or_else(|err| panic!("{}: {err}; run with EUC_FUZZ_BLESS=1", path.display()));
        assert!(
            on_disk == *bytes,
            "{} is stale; run with EUC_FUZZ_BLESS=1",
            path.display()
        );
    }
}

fn id<R: Rpc>(registry: &ReplicationRegistry) -> u16 {
    registry.rpc_id::<R>().unwrap()
}

/// A server RPC message: the kind (8), the tick, the id, the entity it is about, the payload.
fn rpc_message(tick: u64, id: u16, about: Option<NetEntity>, rpc: &impl NetCodec) -> Vec<u8> {
    let mut buf = vec![0u8; 2_048];
    let mut w = BitWriter::new(&mut buf);
    w.write_bits(8, 8).unwrap();
    w.write_bits(tick, 64).unwrap();
    w.write_bits(u64::from(id), 16).unwrap();
    if let Some(n) = about {
        w.write_bits(u64::from(n.to_bits()), 32).unwrap();
    }
    rpc.encode(&mut w).unwrap();
    let n = w.finish();
    buf.truncate(n);
    buf
}

fn with_flags(flags: u8, message: Vec<u8>) -> Vec<u8> {
    let mut out = vec![flags];
    out.extend(message);
    out
}

#[test]
fn the_client_rpc_voxel_seeds_are_current() {
    let (mut world, registry) = fixture::voxel_replication();
    let edits = NetEdits(vec![
        VoxelEdit::set(3, 4, Some(9)),
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [40, 20],
                radius: 3,
            },
            op: EditOp::Blend([20, 16, 12, 160]),
        },
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [30, 30, 4, 4],
            },
            op: EditOp::Raise(-2),
        },
    ]);
    let about = Some(NetEntity::new(3, 0).unwrap());
    let seeds = vec![
        (
            "voxel_edit_batch",
            with_flags(
                ON_EVENTS | VOXEL,
                rpc_message(
                    12,
                    id::<VoxelEditBatch>(&registry),
                    about,
                    &VoxelEditBatch {
                        field: fixture::ID,
                        region_x: 1,
                        region_y: 0,
                        seq: 7,
                        edits,
                    },
                ),
            ),
        ),
        (
            "voxel_region_page",
            with_flags(
                ON_EVENTS | VOXEL,
                rpc_message(
                    13,
                    id::<VoxelRegionPage>(&registry),
                    None,
                    &VoxelRegionPage {
                        field: fixture::ID,
                        region_x: 2,
                        region_y: 1,
                        seq: 7,
                        page: 0,
                        pages: 2,
                        bytes: NetPage((0..200u8).collect()),
                    },
                ),
            ),
        ),
    ];
    for (name, s) in &seeds {
        assert!(s[0] & VOXEL != 0, "{name}");
        // Each decodes; the batch is about an entity a fresh client does not hold.
        let _ = fuzz::client_rpc(&registry, &mut world, s[0] & ON_EVENTS != 0, &s[1..]);
    }
    assert!(fuzz::client_rpc(&registry, &mut world, true, &seeds[1].1[1..]).is_ok());
    check_seeds("client_rpc", &seeds);
}
