//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): the cooked
//! cluster mesh (`MCLM`), fallback mesh (`MFBK`) and impostor (`MIMP`). One test, so the counting
//! allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_geometry_format::impostor::{
    frames_around, level_count_for, Impostor, ImpostorLayout, ImpostorPlane, PlaneFormat,
};
use euc_geometry_format::{decode, encode, Cluster, ClusterMesh, Cut, FallbackMesh, Sphere};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn sphere(x: f32, radius: f32) -> Sphere {
    Sphere {
        center: [x, 0.0, 0.0],
        radius,
    }
}

/// Two level-0 clusters and the one cluster their group was simplified into.
fn small() -> ClusterMesh {
    let group = sphere(0.5, 2.0);
    let leaf = |first_index: u32, x: f32| Cluster {
        first_index,
        index_count: 3,
        section: 0,
        level: 0,
        bounds: sphere(x, 1.0),
        cone_axis: [0.0, 0.0, 1.0],
        cone_cutoff: 0.5,
        error: 0.0,
        lod_bounds: sphere(x, 1.0),
        parent_error: 0.25,
        parent_bounds: group,
    };
    ClusterMesh {
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uv0: Vec::new(),
        indices: vec![0, 1, 2, 2, 1, 3, 0, 1, 3],
        clusters: vec![
            leaf(0, 0.0),
            leaf(3, 1.0),
            Cluster {
                first_index: 6,
                index_count: 3,
                section: 0,
                level: 1,
                bounds: sphere(0.5, 1.5),
                cone_axis: [0.0, 0.0, 1.0],
                cone_cutoff: 0.5,
                error: 0.25,
                lod_bounds: group,
                parent_error: f32::INFINITY,
                parent_bounds: group,
            },
        ],
        section_count: 1,
        bounds_min: [0.0, 0.0, 0.0],
        bounds_max: [1.0, 1.0, 0.0],
    }
}

fn cluster_meshes() -> Vec<Vec<u8>> {
    let mut uvs = small();
    uvs.normals.clear();
    uvs.uv0 = vec![[0.25, 0.75]; 4];
    uvs.section_count = 3;
    [ClusterMesh::default(), small(), uvs]
        .iter()
        .map(encode)
        .collect()
}

fn fallbacks() -> Vec<Vec<u8>> {
    let quad = FallbackMesh {
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uv0: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        sections: vec![(0, 3), (3, 3)],
    };
    let bare = FallbackMesh {
        normals: Vec::new(),
        uv0: Vec::new(),
        sections: vec![(0, 6)],
        ..quad.clone()
    };
    [FallbackMesh::default(), bare, quad]
        .iter()
        .map(FallbackMesh::encode)
        .collect()
}

/// An impostor of `frames` frames of `frame_px` texels with `levels` levels, its bytes counting
/// up so a misplaced level shows.
fn impostor(frames: u16, frame_px: u16, levels: usize, formats: [PlaneFormat; 3]) -> Impostor {
    let mut next = 0u8;
    let mut plane = |format: PlaneFormat| ImpostorPlane {
        format,
        levels: (0..levels)
            .map(|l| {
                let px = u32::from(frames) * (u32::from(frame_px) >> l);
                (0..format.level_bytes(px))
                    .map(|_| {
                        next = next.wrapping_mul(31).wrapping_add(7);
                        next
                    })
                    .collect()
            })
            .collect(),
    };
    Impostor {
        layout: ImpostorLayout::Hemisphere,
        frames,
        frame_px,
        bounds: Sphere {
            center: [0.0, 1.0, 0.0],
            radius: 1.5,
        },
        albedo: plane(formats[0]),
        normal: plane(formats[1]),
        surface: plane(formats[2]),
    }
}

fn impostors() -> Vec<Vec<u8>> {
    let blocks = [PlaneFormat::Bc7, PlaneFormat::Bc5, PlaneFormat::Bc7];
    let mut sphere_layout = impostor(2, 16, usize::from(level_count_for(16)), blocks);
    sphere_layout.layout = ImpostorLayout::Sphere;
    [
        impostor(2, 16, 1, blocks),
        sphere_layout,
        impostor(2, 16, 1, [PlaneFormat::Rgba8; 3]),
        // APIPE-50c's planes.
        impostor(
            2,
            16,
            1,
            [
                PlaneFormat::Etc2Rgba8,
                PlaneFormat::EacRg11,
                PlaneFormat::Etc2Rgba8,
            ],
        ),
    ]
    .iter()
    .map(Impostor::encode)
    .collect()
}

#[test]
fn fuzz_decoders() {
    let cluster_meshes = cluster_meshes();
    let fallbacks = fallbacks();
    let impostors = impostors();
    for s in &cluster_meshes {
        decode(s).unwrap();
    }
    for s in &fallbacks {
        FallbackMesh::decode(s).unwrap();
    }
    for s in &impostors {
        Impostor::decode(s).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(Target::new(
            "geometry_cluster_mesh",
            cluster_meshes,
            |bytes| {
                round_trip(bytes, decode, encode);
                if let Ok(mesh) = decode(bytes) {
                    // What the runtime does next: pick a level and draw it.
                    let _ = mesh.level_count();
                    let _ = mesh.source_triangles();
                    let _ = mesh.cut_indices(&Cut::Error(0.1));
                    let _ = mesh.select(&Cut::View {
                        eye: [3.0, 1.0, -2.0],
                        error_per_distance: 0.05,
                    });
                    let _ = mesh.coarsest_indices();
                }
            },
        ))
        .target(Target::new("geometry_fallback", fallbacks, |bytes| {
            round_trip(bytes, FallbackMesh::decode, FallbackMesh::encode);
            if let Ok(mesh) = FallbackMesh::decode(bytes) {
                let _ = mesh.triangle_count();
            }
        }))
        .target(Target::new("geometry_impostor", impostors, |bytes| {
            round_trip(bytes, Impostor::decode, Impostor::encode);
            if let Ok(imp) = Impostor::decode(bytes) {
                for w in frames_around(imp.layout, imp.frames, [0.3, 0.8, -0.5]) {
                    for level in 0..imp.level_count() {
                        let _ = imp.frame_rect(w.x, w.y, level);
                        let _ = imp.atlas_px(level);
                    }
                }
            }
        }))
        .run_or_panic();
}
