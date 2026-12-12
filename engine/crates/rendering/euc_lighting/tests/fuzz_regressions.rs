//! Inputs the VER-07 fuzz targets found, each refused without a panic or a large allocation.

use euc_lighting::mesh_sdf::{MESH_SDF_EMPTY, MESH_SDF_INSIDE};
use euc_lighting::{BakedCellLighting, BakedProbeGrid, MeshSdf, ProbeVolume};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The largest-allocation counter is global, so a test that measures it holds this lock and no
/// other test in this binary allocates while it measures.
static MEASURE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn measuring() -> std::sync::MutexGuard<'static, ()> {
    MEASURE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A probe volume's header promising 2^20 probes, with no probe after it: refused before the
/// probes (108 bytes each in memory) are reserved.
#[test]
fn a_probe_count_the_bytes_cannot_hold_reserves_nothing() {
    let _measuring = measuring();
    let mut bytes = ProbeVolume::new(WorldPos::ORIGIN, 1.0, [1, 1, 1]).to_bytes();
    bytes.truncate(48);
    for (k, d) in [1024u32, 1024, 1].into_iter().enumerate() {
        bytes[36 + 4 * k..40 + 4 * k].copy_from_slice(&d.to_le_bytes());
    }
    GLOBAL.reset_largest();
    assert!(ProbeVolume::from_bytes(&bytes).is_err());
    assert!(GLOBAL.largest_allocation() < 1 << 16);
}

/// A mesh distance field whose brick grid's product does not fit in 64 bits.
#[test]
fn a_brick_grid_past_u64_is_refused() {
    let _measuring = measuring();
    let sdf = MeshSdf {
        mesh_min: [0.0; 3],
        mesh_max: [1.0; 3],
        lattice_min: [0.0; 3],
        voxel: 1.0,
        band_voxels: 4.0,
        two_sided: false,
        bricks: [1, 1, 1],
        index: vec![MESH_SDF_EMPTY | MESH_SDF_INSIDE | 2],
        data: Vec::new(),
    };
    let mut bytes = sdf.to_bytes();
    // Magic, version, flag, eleven floats: the grid is the three words after them.
    for k in 0..3 {
        bytes[51 + 4 * k..55 + 4 * k].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    assert!(MeshSdf::from_bytes(&bytes).is_err());
}

/// A cell's probe grid whose probe count does not fit in 64 bits.
#[test]
fn a_probe_grid_past_u64_is_refused() {
    let _measuring = measuring();
    let cell = BakedCellLighting {
        keys: vec![Vec3::new(0.0, 1.0, 0.0)],
        key_assets: vec![1],
        probes: Some(BakedProbeGrid {
            origin: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
            spacing_m: 1.0,
            dims: [u32::MAX; 3],
            shadow_sun: false,
            shadow_points: 0,
        }),
        lightmap: None,
        receivers: Vec::new(),
        casters: Vec::new(),
        channel_lights: Vec::new(),
    };
    assert!(cell.check().is_err());
    assert!(BakedCellLighting::decode(&cell.encode()).is_err());
}

/// The LGT-49 review's probe (`reviews/p4m-pr984-review.md`, C1): a full grid of stored
/// bricks, its 2,064 frames each a zstd frame of 64 KiB of zeros, about 47.5 KB in all, with an
/// all-zero index. Refused once the index's frames are decoded and checked, before any sample
/// is reserved: the largest allocation is about the index's 1 MiB, not the payload's 129 MiB.
#[test]
fn a_full_grid_of_tiny_frames_reserves_only_the_index() {
    let _measuring = measuring();
    let sdf = MeshSdf {
        mesh_min: [0.0; 3],
        mesh_max: [1.0; 3],
        lattice_min: [0.0; 3],
        voxel: 1.0,
        band_voxels: 4.0,
        two_sided: false,
        bricks: [1, 1, 1],
        index: vec![MESH_SDF_EMPTY | 2],
        data: Vec::new(),
    };
    let mut bytes = sdf.to_bytes();
    bytes.truncate(51);
    let stored: u32 = 1 << 18;
    for v in [64u32, 64, 64, stored] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let payload = (stored as usize) * (4 + 512);
    let frames = payload.div_ceil(64 * 1024);
    bytes.extend_from_slice(&(frames as u32).to_le_bytes());
    let mut frame = Vec::new();
    for k in 0..frames {
        let piece = (payload - k * 64 * 1024).min(64 * 1024);
        frame.clear();
        euc_compress::compress_zstd(&vec![0u8; piece], 9, None, &mut frame).unwrap();
        bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&frame);
    }
    assert!(bytes.len() < 50_000, "{}", bytes.len());
    GLOBAL.reset_largest();
    let err = MeshSdf::from_bytes(&bytes).unwrap_err();
    let largest = GLOBAL.largest_allocation();
    assert!(err.to_string().contains("out of order"), "{err}");
    assert!(largest < 2 << 20, "{largest}");
}
