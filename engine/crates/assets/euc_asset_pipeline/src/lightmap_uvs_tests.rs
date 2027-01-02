//! LGT-71: the importer setting `lightmap_uvs`, the split of a mesh's streams, and the layout
//! read back from cooked bytes and from LODs.

use std::borrow::Cow;
use std::collections::BTreeMap;

use euc_asset_db::ImporterMeta;
use euc_reflect::settings::SettingValue;

use crate::ir::Submesh;
use crate::{
    decode_cooked_mesh, encode_cooked_mesh, generate_normals, mesh_lod, optimize_mesh,
    with_lightmap_uvs, AssetError, LightmapUvSettings, MeshIr, MorphTargetIr,
};

const ON: LightmapUvSettings = LightmapUvSettings {
    texels_per_m: Some(4.0),
};

fn importer(value: SettingValue) -> ImporterMeta {
    ImporterMeta {
        name: "obj".into(),
        version: 1,
        settings: [("lightmap_uvs".to_string(), value)].into(),
    }
}

/// A mesh of boxes, each from `lo` to `hi`, eight shared corners each, one submesh a box.
fn boxes(name: &str, list: &[([f32; 3], [f32; 3])]) -> MeshIr {
    let mut mesh = MeshIr {
        name: name.into(),
        ..MeshIr::default()
    };
    for (n, (lo, hi)) in list.iter().enumerate() {
        let base = mesh.positions.len() as u32;
        for k in 0..8usize {
            mesh.positions
                .push([0, 1, 2].map(|a| if k >> a & 1 == 0 { lo[a] } else { hi[a] }));
        }
        let quads: [[u32; 4]; 6] = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let first = mesh.indices.len() as u32;
        for [a, b, c, d] in quads {
            mesh.indices.extend([a, b, c, a, c, d].map(|i| base + i));
        }
        mesh.submeshes.push(Submesh {
            first_index: first,
            index_count: 36,
            material: Some(n as u32),
        });
    }
    mesh.normals = generate_normals(&mesh.positions, &mesh.indices);
    mesh.uv0 = mesh.positions.iter().map(|p| [p[0], p[2]]).collect();
    mesh.colors = mesh
        .positions
        .iter()
        .map(|p| [p[1], 0.5, 0.25, 1.0])
        .collect();
    mesh
}

/// An open tube of `sides` sides along y.
fn tube(sides: u32) -> MeshIr {
    let mut mesh = MeshIr {
        name: "tube".into(),
        ..MeshIr::default()
    };
    for k in 0..sides {
        let (s, c) = (std::f32::consts::TAU * k as f32 / sides as f32).sin_cos();
        mesh.positions.extend([[c, 0.0, s], [c, 2.0, s]]);
        let (a, b) = (2 * k, 2 * ((k + 1) % sides));
        mesh.indices.extend([a, a + 1, b + 1, a, b + 1, b]);
    }
    mesh.normals = generate_normals(&mesh.positions, &mesh.indices);
    mesh
}

/// A wall with a doorway cut out of it, one face: the chart is not convex.
fn door_wall() -> MeshIr {
    let positions = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 2.0],
        [2.0, 2.0],
        [2.0, 0.0],
        [4.0, 0.0],
        [4.0, 3.0],
        [0.0, 3.0],
    ]
    .map(|[x, y]: [f32; 2]| [x, y, 0.0])
    .to_vec();
    let indices = vec![0, 1, 2, 0, 2, 7, 2, 3, 7, 3, 6, 7, 3, 4, 5, 3, 5, 6];
    MeshIr {
        name: "door wall".into(),
        normals: generate_normals(&positions, &indices),
        positions,
        indices,
        ..MeshIr::default()
    }
}

/// A sheet of `n` by `n` quads over 4 m, with bumps.
fn bumpy(n: u32) -> MeshIr {
    let mut mesh = MeshIr {
        name: "bumpy".into(),
        ..MeshIr::default()
    };
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (4.0 * i as f32 / n as f32, 4.0 * j as f32 / n as f32);
            mesh.positions
                .push([x, 0.8 * (2.0 * x).sin() * (2.5 * z).cos(), z]);
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            let (b, c) = (a + 1, a + n + 1);
            mesh.indices.extend([a, c, b, b, c, c + 1]);
        }
    }
    mesh.normals = generate_normals(&mesh.positions, &mesh.indices);
    mesh
}

fn uv_corners(mesh: &MeshIr) -> Vec<[[f32; 2]; 3]> {
    mesh.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| t.map(|i| mesh.uv1[i as usize]))
        .collect()
}

/// Whether two triangles overlap by more than `slack`: none of their six edges has the whole of one
/// on its own side and the whole of the other on the far side.
fn overlap(a: &[[f32; 2]; 3], b: &[[f32; 2]; 3], slack: f32) -> bool {
    for t in [a, b] {
        for k in 0..3 {
            let (p, q) = (t[k], t[(k + 1) % 3]);
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            let length = (dx * dx + dy * dy).sqrt();
            if length == 0.0 {
                continue;
            }
            let along = |t: &[[f32; 2]; 3]| {
                let d = t.map(|v| (dx * (v[1] - p[1]) - dy * (v[0] - p[0])) / length);
                let low = d[0].min(d[1]).min(d[2]);
                let high = d[0].max(d[1]).max(d[2]);
                (low, high)
            };
            let ((a_low, a_high), (b_low, b_high)) = (along(a), along(b));
            if a_high <= b_low + slack || b_high <= a_low + slack {
                return false;
            }
        }
    }
    true
}

fn assert_no_overlap(mesh: &MeshIr) {
    let triangles = uv_corners(mesh);
    for (i, a) in triangles.iter().enumerate() {
        for (j, b) in triangles.iter().enumerate().skip(i + 1) {
            assert!(
                !overlap(a, b, 1e-5),
                "{}: {i} {a:?} and {j} {b:?}",
                mesh.name
            );
        }
    }
}

#[test]
fn the_setting_reads_and_refuses_bad_values() {
    let read = |v| LightmapUvSettings::from_importer(Some(&importer(v)));
    let none = LightmapUvSettings::default();
    assert_eq!(LightmapUvSettings::from_importer(None).unwrap(), none);
    assert_eq!(read(SettingValue::Bool(false)).unwrap(), none);
    assert_eq!(read(SettingValue::Bool(true)).unwrap(), ON);
    for (value, want) in [
        (SettingValue::Int(8), 8.0),
        (SettingValue::Float(0.25), 0.25),
        (SettingValue::Int(64), 64.0),
    ] {
        assert_eq!(read(value).unwrap().texels_per_m, Some(want));
    }
    for value in [
        SettingValue::Int(0),
        SettingValue::Int(65),
        SettingValue::Float(0.2),
        SettingValue::Float(f64::NAN),
        SettingValue::Text("yes".into()),
    ] {
        let err = read(value).unwrap_err().to_string();
        assert!(err.contains("lightmap_uvs"), "{err}");
    }
}

#[test]
fn a_split_mesh_has_the_same_triangles_materials_and_streams() {
    let two = [
        ([0.0; 3], [1.0, 2.0, 0.5]),
        ([3.0, 0.0, 0.0], [4.0, 1.0, 1.0]),
    ];
    for mesh in [boxes("one", &two[..1]), boxes("two", &two)] {
        let lit = with_lightmap_uvs(&mesh, &ON).unwrap();
        assert!(matches!(lit, Cow::Owned(_)));
        lit.validate().unwrap();
        assert!(lit.lightmap_resolution >= 16);
        assert_eq!(lit.submeshes, mesh.submeshes);
        assert_eq!(lit.indices.len(), mesh.indices.len());
        assert!(lit.vertex_count() > mesh.vertex_count());
        for (new, old) in lit.indices.iter().zip(&mesh.indices) {
            let (n, o) = (*new as usize, *old as usize);
            assert_eq!(lit.positions[n], mesh.positions[o]);
            assert_eq!(lit.normals[n], mesh.normals[o]);
            assert_eq!(lit.uv0[n], mesh.uv0[o]);
            assert_eq!(lit.colors[n], mesh.colors[o]);
        }
        assert_no_overlap(&lit);
        // Without the setting it is the mesh itself.
        let off = with_lightmap_uvs(&mesh, &LightmapUvSettings::default()).unwrap();
        assert!(matches!(off, Cow::Borrowed(_)));
    }
}

#[test]
fn a_second_set_of_the_source_and_moving_meshes_are_left_alone() {
    let plain = boxes("box", &[([0.0; 3], [1.0; 3])]);
    let n = plain.vertex_count();
    let authored = MeshIr {
        uv1: plain.uv0.clone(),
        ..plain.clone()
    };
    let skinned = MeshIr {
        joints: vec![[0; 4]; n],
        weights: vec![[1.0, 0.0, 0.0, 0.0]; n],
        ..plain.clone()
    };
    let morphed = MeshIr {
        morph_targets: vec![MorphTargetIr {
            name: "up".into(),
            deltas: vec![[0.0, 1.0, 0.0]; n],
            normal_deltas: Vec::new(),
        }],
        ..plain
    };
    for mesh in [authored, skinned, morphed] {
        let same = with_lightmap_uvs(&mesh, &ON).unwrap();
        assert!(matches!(same, Cow::Borrowed(_)));
        assert_eq!(same.lightmap_resolution, 0);
    }
}

#[test]
fn a_mesh_that_cannot_be_laid_out_is_an_error_that_names_it() {
    let mut mesh = boxes("crate", &[([0.0; 3], [1.0; 3])]);
    mesh.positions[3][1] = f32::INFINITY;
    let err = with_lightmap_uvs(&mesh, &ON).unwrap_err();
    assert!(matches!(err, AssetError::Mesh(_)));
    let err = err.to_string();
    assert!(
        err.contains("crate") && err.contains("lightmap_uvs"),
        "{err}"
    );
}

#[test]
fn no_two_triangles_of_a_cooked_mesh_overlap() {
    for mesh in [
        boxes("box", &[([0.0; 3], [4.0, 3.0, 0.2])]),
        tube(12),
        door_wall(),
    ] {
        let lit = with_lightmap_uvs(&mesh, &ON).unwrap();
        let (cooked, _) = optimize_mesh(&lit).unwrap();
        let bytes = encode_cooked_mesh(&cooked).unwrap();
        let back = decode_cooked_mesh(&bytes).unwrap();
        assert_eq!(back.lightmap_resolution, lit.lightmap_resolution);
        assert_eq!(back.triangle_count(), mesh.triangle_count());
        assert_no_overlap(&back);
        // Another mesh stays version 3; this one is version 4 and comes back whole.
        assert_eq!(bytes[4..6], 4u16.to_le_bytes());
        assert_eq!(encode_cooked_mesh(&back).unwrap(), bytes);
        let (plain, _) = optimize_mesh(&mesh).unwrap();
        assert_eq!(
            encode_cooked_mesh(&plain).unwrap()[4..6],
            3u16.to_le_bytes()
        );
    }
}

#[test]
fn a_damaged_version_4_mesh_is_refused() {
    let mesh = boxes("box", &[([0.0; 3], [1.0; 3])]);
    let lit = with_lightmap_uvs(&mesh, &ON).unwrap();
    let bytes = encode_cooked_mesh(&lit).unwrap();
    let size = bytes.len() - 4;
    assert!(decode_cooked_mesh(&bytes).is_ok());
    for bad in [0u32, 8193, u32::MAX] {
        let mut damaged = bytes.clone();
        damaged[size..].copy_from_slice(&bad.to_le_bytes());
        assert!(decode_cooked_mesh(&damaged).is_err(), "{bad}");
    }
    for cut in 1..=5 {
        assert!(decode_cooked_mesh(&bytes[..bytes.len() - cut]).is_err());
    }
    // A mesh without a second set that says it has a layout: version 4 with a size at its end.
    let mut bare = encode_cooked_mesh(&mesh).unwrap();
    bare[4..6].copy_from_slice(&4u16.to_le_bytes());
    assert!(decode_cooked_mesh(&bare).is_err());
    bare.extend(64u32.to_le_bytes());
    assert!(decode_cooked_mesh(&bare).is_err());
    // Nor is one written.
    let wrong = MeshIr {
        lightmap_resolution: 64,
        ..mesh
    };
    assert!(encode_cooked_mesh(&wrong).is_err());
}

/// The chart of each triangle: triangles that share a vertex of the split mesh are in one.
fn charts(mesh: &MeshIr) -> Vec<u32> {
    let mut root: Vec<u32> = (0..mesh.vertex_count() as u32).collect();
    fn find(root: &mut [u32], mut v: u32) -> u32 {
        while root[v as usize] != v {
            root[v as usize] = root[root[v as usize] as usize];
            v = root[v as usize];
        }
        v
    }
    for t in mesh.indices.as_chunks::<3>().0 {
        for k in 1..3 {
            let (a, b) = (find(&mut root, t[0]), find(&mut root, t[k]));
            root[a as usize] = b;
        }
    }
    (0..mesh.vertex_count() as u32)
        .map(|v| find(&mut root, v))
        .collect()
}

#[test]
fn every_triangle_of_every_lod_lies_in_one_chart() {
    let sheet = bumpy(40);
    let lit = with_lightmap_uvs(&sheet, &ON).unwrap();
    let (finest, _) = optimize_mesh(&lit).unwrap();
    // No vertex is made or moved, so a LOD's UV names its chart.
    let chart_of = charts(&finest);
    let count = chart_of
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    assert!(count > 4, "{count} charts");
    let by_uv: BTreeMap<[u32; 2], u32> = finest
        .uv1
        .iter()
        .zip(&chart_of)
        .map(|(uv, chart)| (uv.map(f32::to_bits), *chart))
        .collect();
    let settings = mesh_lod::MeshLodSettings {
        lods: 6,
        ratio: 0.5,
    };
    let set = crate::cook_mesh_lods(&finest, encode_cooked_mesh(&finest).unwrap(), &settings);
    let levels = crate::split_mesh_levels(&set.unwrap()).expect("LODs");
    assert!(levels.len() >= 2);
    for level in levels {
        let lod = decode_cooked_mesh(&level).unwrap();
        assert_eq!(lod.lightmap_resolution, finest.lightmap_resolution);
        for t in lod.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| by_uv[&lod.uv1[i as usize].map(f32::to_bits)]);
            assert!(a == b && b == c, "a triangle over charts {a}, {b} and {c}");
        }
    }
}

/// LGT-71's cost: vertices, cooked bytes and the time of the mesh's cook with and without the setting.
#[test]
#[ignore = "a measurement"]
#[allow(clippy::disallowed_methods)]
fn measure_what_lightmap_uvs_cost() {
    let _alone = euc_verify_harness::bench::exclusive();
    let cube = boxes("cube", &[([-0.5; 3], [0.5; 3])]);
    for mesh in [cube, tube(2_500), bumpy(50), bumpy(224)] {
        for settings in [LightmapUvSettings::default(), ON] {
            let started = std::time::Instant::now();
            let laid_out = with_lightmap_uvs(&mesh, &settings).unwrap();
            let (cooked, stats) = optimize_mesh(&laid_out).unwrap();
            let bytes = encode_cooked_mesh(&cooked).unwrap().len();
            println!(
                "measure: {}, {} triangles, {:?}: {} vertices, {bytes} bytes, {:.1} ms, a layout of {}",
                mesh.name,
                mesh.triangle_count(),
                settings.texels_per_m,
                stats.vertices_out,
                started.elapsed().as_secs_f64() * 1000.0,
                cooked.lightmap_resolution
            );
        }
    }
}
