//! Inputs the VER-07 fuzz targets found, each refused (or counted) without a panic.

use euc_geometry_format::{decode, encode, Cluster, ClusterMesh, Sphere};

fn one_cluster(level: u16, index_count: u32) -> ClusterMesh {
    let sphere = Sphere {
        center: [0.0; 3],
        radius: 1.0,
    };
    let cluster = Cluster {
        first_index: 0,
        index_count,
        section: 0,
        level,
        bounds: sphere,
        cone_axis: [0.0, 0.0, 1.0],
        cone_cutoff: 1.0,
        error: 0.0,
        lod_bounds: sphere,
        parent_error: f32::INFINITY,
        parent_bounds: sphere,
    };
    ClusterMesh {
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        indices: vec![0, 1, 2],
        clusters: vec![cluster],
        section_count: 1,
        ..ClusterMesh::default()
    }
}

/// A cluster at level 65,535: its mesh's level count would not fit in a `u16`.
#[test]
fn a_cluster_at_the_last_level_is_refused() {
    let mesh = one_cluster(u16::MAX, 3);
    assert!(mesh.validate().is_err());
    assert!(decode(&encode(&mesh)).is_err());
    assert_eq!(one_cluster(u16::MAX - 1, 3).level_count(), u16::MAX);
}

/// Clusters sharing their indices can promise more source triangles than a `u32` holds.
#[test]
fn source_triangles_saturate() {
    let mut mesh = one_cluster(0, u32::MAX - 2);
    for _ in 0..3 {
        mesh.clusters.push(mesh.clusters[0]);
    }
    assert_eq!(mesh.source_triangles(), u32::MAX);
}
