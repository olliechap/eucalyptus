//! The cluster mesh's rendered quality gate (GEOM-14, GEOM-21): a cut the runtime rule picks at
//! one pixel of error, drawn at three distances, against the full-resolution mesh, by FLIP. The
//! module spec asks for a mean of at most 0.01 per test mesh at three distances. The test mesh
//! carries smooth normals, as every cooked mesh does, so the builder weighs a normal's change
//! in its error as the cook step builds it. Runs on whatever adapter is present (lavapipe in
//! CI) and returns early without one.

use std::collections::BTreeMap;

use euc_geometry_build::{build_cluster_mesh, ClusterBuildSettings, ClusterMesh, Cut, SourceMesh};
use euc_math::{DVec3, WorldPos};
use euc_renderer::{FrameInput, InstanceDesc, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;
use euc_verify::image::{flip, Image};

const SIZE: u32 = 256;
const FOV: f32 = 1.0;
/// The spec's bound on the mean FLIP of a cut against the full mesh.
const FLIP_MEAN: f32 = 0.01;
/// Pixels per degree for FLIP: a 256-pixel view one radian high.
const PPD: f32 = SIZE as f32 / (FOV * 180.0 / std::f32::consts::PI);

/// A lumpy sphere about 1.1 m across of `rings × sides` quads with smooth normals: a stand-in
/// for a scanned rock.
fn rock(rings: u32, sides: u32) -> SourceMesh {
    let mut mesh = SourceMesh::default();
    for ring in 0..=rings {
        let v = ring as f32 / rings as f32;
        let theta = v * std::f32::consts::PI;
        for side in 0..=sides {
            let u = side as f32 / sides as f32;
            let phi = u * std::f32::consts::TAU;
            let r = 0.5
                * (1.0
                    + 0.08 * (3.0 * theta).sin() * (5.0 * phi).cos()
                    + 0.03 * (11.0 * theta + 7.0 * phi).sin()
                    + 0.01 * (29.0 * theta).sin() * (31.0 * phi).sin());
            let n = [
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            ];
            mesh.positions.push(n.map(|c| c * r));
            mesh.uv0.push([u, v]);
        }
    }
    let row = sides + 1;
    for ring in 0..rings {
        for side in 0..sides {
            let a = ring * row + side;
            let (b, c, d) = (a + 1, a + row, a + row + 1);
            mesh.indices.extend([a, c, b, b, c, d]);
        }
    }
    mesh.normals = welded_normals(&mesh);
    mesh
}

/// Smooth normals, area-weighted over every triangle at a position, so the two copies of a
/// vertex on the uv seam share one, as an importer computes them.
fn welded_normals(mesh: &SourceMesh) -> Vec<[f32; 3]> {
    let key = |p: [f32; 3]| p.map(f32::to_bits);
    let mut sums: BTreeMap<[u32; 3], [f64; 3]> = BTreeMap::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| mesh.positions[i as usize].map(f64::from));
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        for i in t {
            let sum = sums.entry(key(mesh.positions[*i as usize])).or_default();
            for k in 0..3 {
                sum[k] += n[k];
            }
        }
    }
    mesh.positions
        .iter()
        .map(|p| {
            let n = sums[&key(*p)];
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
            n.map(|c| (c / length) as f32)
        })
        .collect()
}

fn mesh_data(clusters: &ClusterMesh, indices: Vec<u32>) -> MeshData {
    let mut data = MeshData::new(clusters.positions.clone(), indices);
    data.uvs = clusters.uv0.clone();
    // The source's normals for both, as the runtime draws a cut.
    data.normals = clusters.normals.clone();
    data
}

/// The output of `mesh` drawn alone from `distance` metres down −Z.
fn draw(r: &mut Renderer, mesh: &MeshData, distance: f32) -> Image {
    let device = r.device().clone();
    let scene = r.scene_mut();
    let handle = scene.meshes_mut().upload(&device, mesh).unwrap();
    let geometry = scene.meshes_mut().single(handle).unwrap();
    let id = scene
        .spawn(InstanceDesc::new(geometry, WorldPos::ORIGIN))
        .unwrap();
    let view = View::perspective(
        ViewId(0),
        WorldPos(DVec3::new(0.0, 0.0, distance as f64)),
        FOV,
        SIZE,
        SIZE,
    );
    for _ in 0..2 {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .expect("frame");
    }
    let rgba = r.capture(view.id).unwrap().to_rgba8().unwrap();
    r.scene_mut().despawn(id);
    Image::new(SIZE, SIZE, rgba).unwrap()
}

/// Mean FLIP of the cut at `threshold_px` pixels of error against the full mesh at each distance.
fn flip_at(distances: &[f32], threshold_px: f32) -> Option<Vec<(f32, f32, u32, u32)>> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let source = rock(240, 320);
    let (clusters, stats) = build_cluster_mesh(&source, &ClusterBuildSettings::default()).unwrap();
    assert!(stats.levels >= 5, "{stats:?}");
    assert_eq!(clusters.normals.len(), clusters.positions.len());
    let full_mesh = mesh_data(&clusters, clusters.cut_indices(&Cut::Error(0.0)));
    // One pixel of error at the view's centre: the angle a pixel covers.
    let error_per_distance = threshold_px * 2.0 * (FOV * 0.5).tan() / SIZE as f32;
    let mut out = Vec::new();
    for distance in distances {
        let cut = Cut::View {
            eye: [0.0, 0.0, *distance],
            error_per_distance,
        };
        let cut_mesh = mesh_data(&clusters, clusters.cut_indices(&cut));
        let full = draw(&mut r, &full_mesh, *distance);
        let drawn = draw(&mut r, &cut_mesh, *distance);
        let result = flip(&full, &drawn, PPD, &[]).unwrap();
        out.push((
            *distance,
            result.mean,
            full_mesh.indices.len() as u32 / 3,
            cut_mesh.indices.len() as u32 / 3,
        ));
    }
    assert_eq!(r.device().take_validation_errors(), Vec::new());
    Some(out)
}

#[test]
fn a_one_pixel_cut_looks_like_the_full_mesh_at_three_distances() {
    let Some(results) = flip_at(&[2.5, 6.0, 15.0], 1.0) else {
        return;
    };
    for (distance, mean, full, cut) in &results {
        println!("{distance} m: FLIP mean {mean:.4}, {cut} of {full} triangles");
    }
    // Each cut draws fewer triangles the farther it is.
    assert!(results.windows(2).all(|w| w[1].3 < w[0].3), "{results:?}");
    assert!(
        results.iter().all(|(_, _, full, cut)| cut < full),
        "{results:?}"
    );
    // The spec's bound at every distance (GEOM-21). On lavapipe the means are about 0.0090,
    // 0.0023 and 0.0007.
    for (distance, mean, _, _) in &results {
        assert!(
            *mean <= FLIP_MEAN,
            "at {distance} m the cut's FLIP mean is {mean}, over {FLIP_MEAN}"
        );
    }
}
