//! LGT-08: mesh distance fields as a cook step. The field matches the analytic distance of
//! shapes whose distance is known, signs hold on open meshes, two-sided fields are unsigned, the
//! cooked bytes are the in-thread bake's on any worker count and pinned, damage never panics,
//! and fields stay within their size budget.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_ddc::{CacheKey, DerivedDataCache, StepRunner};
use euc_lighting::mesh_sdf::{MeshSdf, MESH_SDF_BRICK, MESH_SDF_BRICK_CELLS, MESH_SDF_EMPTY};
use euc_lighting_bake::{bake_mesh_sdf, BakeError, MeshSdfBaker, MeshSdfSettings};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-mesh-sdf-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &Path, workers: usize, verify_pct: u32) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
        .with_workers(workers)
        .with_verify_pct(verify_pct)
}

type Tri = [[f32; 3]; 3];

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}
fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = len(a);
    a.map(|v| v / l)
}

/// The cube `[-h, h]³` wound to face out, without the faces `skip` names (0..6: -x, +x, -y, +y,
/// -z, +z).
fn cube(h: f32, skip: &[usize]) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    for face in 0..6usize {
        if skip.contains(&face) {
            continue;
        }
        let axis = face / 2;
        let s = if face % 2 == 0 { -1.0 } else { 1.0 };
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let base = positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let mut p = [0.0f32; 3];
            p[axis] = s * h;
            p[u] = a * h;
            p[v] = b * h;
            positions.push(p);
        }
        // (u, v, axis) is right-handed, so counter-clockwise in (u, v) faces +axis.
        if s > 0.0 {
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        } else {
            indices.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
        }
    }
    (positions, indices)
}

/// An icosphere of radius `r`, subdivided `levels` times, wound to face out.
fn icosphere(r: f32, levels: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let t = (1.0 + 5.0f32.sqrt()) / 2.0;
    let mut positions: Vec<[f32; 3]> = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
    .map(normalize)
    .to_vec();
    let mut faces: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..levels {
        let mut mids = std::collections::BTreeMap::new();
        let mut mid = |a: u32, b: u32, positions: &mut Vec<[f32; 3]>| {
            *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let (pa, pb) = (positions[a as usize], positions[b as usize]);
                positions.push(normalize([0, 1, 2].map(|k| pa[k] + pb[k])));
                positions.len() as u32 - 1
            })
        };
        let mut next = Vec::new();
        for [a, b, c] in faces {
            let ab = mid(a, b, &mut positions);
            let bc = mid(b, c, &mut positions);
            let ca = mid(c, a, &mut positions);
            next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = next;
    }
    let positions = positions.into_iter().map(|p| p.map(|v| v * r)).collect();
    (positions, faces.into_iter().flatten().collect())
}

fn triangles(positions: &[[f32; 3]], indices: &[u32]) -> Vec<Tri> {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [0, 1, 2].map(|k| positions[t[k] as usize]))
        .collect()
}

/// The distance from `p` to a triangle, by projecting onto its plane and its three edges.
fn tri_distance(p: [f32; 3], t: &Tri) -> f32 {
    let seg = |a: [f32; 3], b: [f32; 3]| {
        let ab = sub(b, a);
        let s = (dot(sub(p, a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
        len(sub(p, [0, 1, 2].map(|k| a[k] + ab[k] * s)))
    };
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let n = normalize([
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ]);
    let h = dot(sub(p, t[0]), n);
    let q = [0, 1, 2].map(|k| p[k] - n[k] * h);
    // Inside the triangle when q is on the inner side of every edge.
    let inside = (0..3).all(|i| {
        let (a, b) = (t[i], t[(i + 1) % 3]);
        let e = sub(b, a);
        let c = [
            e[1] * (q[2] - a[2]) - e[2] * (q[1] - a[1]),
            e[2] * (q[0] - a[0]) - e[0] * (q[2] - a[2]),
            e[0] * (q[1] - a[1]) - e[1] * (q[0] - a[0]),
        ];
        dot(c, n) >= 0.0
    });
    if inside {
        h.abs()
    } else {
        seg(t[0], t[1]).min(seg(t[1], t[2])).min(seg(t[2], t[0]))
    }
}

fn mesh_distance(p: [f32; 3], tris: &[Tri]) -> f32 {
    tris.iter()
        .map(|t| tri_distance(p, t))
        .fold(f32::MAX, f32::min)
}

/// Every stored sample: its position and its decoded distance.
fn stored_samples(sdf: &MeshSdf) -> Vec<([f32; 3], f32)> {
    let mut out = Vec::new();
    let [bx, by, _] = sdf.bricks;
    let n = MESH_SDF_BRICK;
    for (slot, e) in sdf.index.iter().enumerate() {
        if e & MESH_SDF_EMPTY != 0 {
            continue;
        }
        let slot = slot as u32;
        let b = [slot % bx, slot / bx % by, slot / (bx * by)];
        let base = *e as usize * (n * n * n) as usize;
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let at = [x, y, z];
                    let p = [0, 1, 2].map(|k| {
                        sdf.lattice_min[k]
                            + (b[k] * MESH_SDF_BRICK_CELLS + at[k]) as f32 * sdf.voxel
                    });
                    let q = sdf.data[base + (x + n * (y + n * z)) as usize];
                    out.push((p, sdf.decode_sample(q)));
                }
            }
        }
    }
    out
}

fn box_sdf(p: [f32; 3], h: f32) -> f32 {
    let q = p.map(|v| v.abs() - h);
    let outside = len(q.map(|v| v.max(0.0)));
    outside + q[0].max(q[1]).max(q[2]).min(0.0)
}

fn cooked(positions: &[[f32; 3]], indices: &[u32]) -> Vec<u8> {
    let mesh = MeshIr {
        name: "sdf".into(),
        positions: positions.to_vec(),
        normals: positions.iter().map(|p| normalize(*p)).collect(),
        indices: indices.to_vec(),
        ..MeshIr::default()
    };
    encode_cooked_mesh(&mesh).unwrap()
}

#[test]
fn a_box_field_matches_the_analytic_distance() {
    let (positions, indices) = cube(0.5, &[]);
    let sdf = bake_mesh_sdf(&positions, &indices, &MeshSdfSettings::default()).unwrap();
    assert_eq!(sdf.mesh_min, [-0.5; 3]);
    assert_eq!(sdf.mesh_max, [0.5; 3]);
    let band = sdf.band_voxels * sdf.voxel;
    let step = band / 127.0;
    let samples = stored_samples(&sdf);
    assert!(!samples.is_empty());
    for (p, d) in &samples {
        let exact = box_sdf(*p, 0.5).clamp(-band, band);
        assert!(
            (d - exact).abs() <= 0.5 * step + 1e-4,
            "{p:?}: {d} vs {exact}"
        );
    }
    // Between lattice points, a trilinear read is within a cell's half diagonal.
    for i in 0..2000u32 {
        let h = i.wrapping_mul(2_654_435_761);
        let p = [h, h >> 10, h >> 20].map(|v| (v & 1023) as f32 / 1023.0 * 1.6 - 0.8);
        let exact = box_sdf(p, 0.5);
        let d = sdf.sample(p);
        if exact.abs() < band - sdf.voxel {
            assert!(
                (d - exact).abs() <= 0.87 * sdf.voxel + step,
                "{p:?}: {d} vs {exact}"
            );
        } else {
            // Beyond the band the field only promises the side and a lower bound.
            assert_eq!(d < 0.0, exact < 0.0, "{p:?}: {d} vs {exact}");
            assert!(d.abs() <= exact.abs() + 0.87 * sdf.voxel + step, "{p:?}");
        }
    }
    // The centre of the box is deep inside.
    assert!(sdf.sample([0.0; 3]) < 0.0);
    // Outside the lattice: a lower bound, the distance to the lattice plus the band.
    let far = sdf.sample([3.0, 0.0, 0.0]);
    assert!(far > 1.5 && far <= 2.5, "{far}");
}

#[test]
fn a_sphere_field_matches_the_mesh_distance() {
    let (positions, indices) = icosphere(1.0, 2);
    let tris = triangles(&positions, &indices);
    let sdf = bake_mesh_sdf(&positions, &indices, &MeshSdfSettings::default()).unwrap();
    let band = sdf.band_voxels * sdf.voxel;
    let step = band / 127.0;
    // The inscribed radius of the facets: inside it a point is surely inside the mesh.
    let inner = tris
        .iter()
        .map(|t| tri_distance([0.0; 3], t))
        .fold(f32::MAX, f32::min);
    for (p, d) in stored_samples(&sdf) {
        let exact = mesh_distance(p, &tris).min(band);
        assert!(
            (d.abs() - exact).abs() <= 0.5 * step + 1e-4,
            "{p:?}: {d} vs {exact}"
        );
        let r = len(p);
        if r < inner - 1e-3 {
            assert!(d <= 0.0, "{p:?} is inside: {d}");
        } else if r > 1.0 + 1e-3 {
            assert!(d >= 0.0, "{p:?} is outside: {d}");
        }
    }
}

#[test]
fn an_open_mesh_still_gets_a_sign() {
    // The unit box without its top: inside points still see back faces on most rays.
    let (positions, indices) = cube(0.5, &[3]);
    let sdf = bake_mesh_sdf(&positions, &indices, &MeshSdfSettings::default()).unwrap();
    let mut checked = 0;
    for (p, d) in stored_samples(&sdf) {
        if p.iter().all(|v| v.abs() < 0.45) && p[1] < 0.3 {
            assert!(d < 0.0, "{p:?} is inside the open box: {d}");
            checked += 1;
        }
        if p.iter().any(|v| v.abs() > 0.55) && p[1] < 0.2 {
            assert!(d > 0.0, "{p:?} is outside the open box: {d}");
        }
    }
    assert!(checked > 0);
    assert!(sdf.sample([0.0, -0.2, 0.0]) < 0.0);
}

#[test]
fn a_two_sided_field_is_unsigned() {
    let (positions, indices) = cube(0.5, &[]);
    let settings = MeshSdfSettings {
        two_sided: true,
        ..MeshSdfSettings::default()
    };
    let sdf = bake_mesh_sdf(&positions, &indices, &settings).unwrap();
    assert!(sdf.two_sided);
    assert!(sdf.data.iter().all(|q| *q >= 0));
    // Deep inside reads as far from the surface, not inside it.
    assert!(sdf.sample([0.0; 3]) >= 0.0);
    // A lone quad: both sides positive.
    let (q, qi) = cube(0.5, &[0, 1, 2, 4, 5]);
    let sdf = bake_mesh_sdf(&q, &qi, &settings).unwrap();
    assert!(sdf.sample([0.0, 0.3, 0.0]) > 0.0 && sdf.sample([0.0, 0.7, 0.0]) > 0.0);
}

#[test]
fn the_cooked_field_is_the_bake_on_any_worker_count() {
    let (a, b) = (scratch("a"), scratch("b"));
    let (positions, indices) = icosphere(0.75, 1);
    let mesh = cooked(&positions, &indices);
    let settings = MeshSdfSettings::default();
    let expected = bake_mesh_sdf(&positions, &indices, &settings).unwrap();

    let four = runner_at(&a, 4, 100);
    let first = MeshSdfBaker { runner: &four }
        .bake(&mesh, &settings)
        .unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.verified, Some(true));
    assert_eq!(first.sdf, expected);
    assert_eq!(first.bytes, expected.to_bytes());

    let three = runner_at(&b, 3, 0);
    let other = MeshSdfBaker { runner: &three }
        .bake(&mesh, &settings)
        .unwrap();
    assert!(!other.cache_hit);
    assert_eq!(other.bytes, first.bytes);
    assert_eq!(other.key, first.key);

    let one = runner_at(&a, 1, 0);
    let hit = MeshSdfBaker { runner: &one }
        .bake(&mesh, &settings)
        .unwrap();
    assert!(hit.cache_hit);
    assert_eq!(hit.bytes, first.bytes);

    // Every input changes the key.
    let baker = MeshSdfBaker { runner: &one };
    let changed = [
        MeshSdfSettings {
            voxels_per_m: 9.0,
            ..settings
        },
        MeshSdfSettings {
            min_resolution: 9,
            ..settings
        },
        MeshSdfSettings {
            max_resolution: 63,
            ..settings
        },
        MeshSdfSettings {
            band_voxels: 3.0,
            ..settings
        },
        MeshSdfSettings {
            two_sided: true,
            ..settings
        },
        MeshSdfSettings {
            inside_fraction: 0.5,
            ..settings
        },
    ];
    for s in changed {
        assert_ne!(baker.key(&mesh, &s), first.key, "{s:?}");
    }
    let (p2, i2) = icosphere(0.75, 2);
    assert_ne!(baker.key(&cooked(&p2, &i2), &settings), first.key);

    // Only positions and triangles are read: other normals cook to the same field.
    let mut ir = euc_asset_pipeline::decode_cooked_mesh(&mesh).unwrap();
    ir.normals.iter_mut().for_each(|n| *n = [0.0, 1.0, 0.0]);
    let renormaled = encode_cooked_mesh(&ir).unwrap();
    let same = baker.bake(&renormaled, &settings).unwrap();
    assert!(!same.cache_hit);
    assert_eq!(same.bytes, first.bytes);

    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn the_field_bytes_are_pinned() {
    let (positions, indices) = icosphere(0.6, 1);
    let mut skewed = positions.clone();
    skewed.iter_mut().for_each(|p| p[1] *= 1.7);
    let sdf = bake_mesh_sdf(&skewed, &indices, &MeshSdfSettings::default()).unwrap();
    let bytes = sdf.to_bytes();
    let hash = CacheKey::builder("pin", 1).input("sdf", &bytes).finish();
    assert_eq!(
        hash.to_hex(),
        "47727f14991bcea6ce9f879eff3faea2be84b8eddca05ea2c04ccc83585856f1",
        "the mesh SDF's bytes changed: bump MESH_SDF_STEP_VERSION and repin"
    );
    // The field itself is the one step version 1 pinned (LGT-49 changed only how it is
    // stored): the pinned bytes decode to it, and its version 1 bytes hash as they did.
    assert_eq!(MeshSdf::from_bytes(&bytes).unwrap(), sdf);
    let v1 = CacheKey::builder("pin", 1)
        .input("sdf", &sdf.to_bytes_v1())
        .finish();
    assert_eq!(
        v1.to_hex(),
        "9a94a9112d5182a2f1d36f34be09bde49cd84569f776663dd1d672b6a76b4027"
    );
}

#[test]
fn fields_and_settings_round_trip_and_damage_never_panics() {
    let (positions, indices) = cube(0.5, &[]);
    let settings = MeshSdfSettings::default();
    let sdf = bake_mesh_sdf(&positions, &indices, &settings).unwrap();
    let bytes = sdf.to_bytes();
    assert_eq!(MeshSdf::from_bytes(&bytes).unwrap(), sdf);
    let encoded = settings.encode();
    assert_eq!(MeshSdfSettings::decode(&encoded).unwrap(), settings);
    for cut in 0..encoded.len() {
        assert!(MeshSdfSettings::decode(&encoded[..cut]).is_err());
    }
    for cut in (0..bytes.len()).step_by(7) {
        assert!(MeshSdf::from_bytes(&bytes[..cut]).is_err());
    }
    for at in 0..bytes.len().min(4096) {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0xA5;
        let _ = MeshSdf::from_bytes(&damaged);
    }
    for at in 0..encoded.len() {
        let mut damaged = encoded.clone();
        damaged[at] ^= 0xA5;
        let _ = MeshSdfSettings::decode(&damaged);
    }
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert!(MeshSdfSettings::decode(&trailing).is_err());
}

#[test]
fn bad_meshes_and_settings_are_refused() {
    let (positions, indices) = cube(0.5, &[]);
    let ok = MeshSdfSettings::default();
    let bad_settings = [
        MeshSdfSettings {
            voxels_per_m: 0.0,
            ..ok
        },
        MeshSdfSettings {
            voxels_per_m: f32::NAN,
            ..ok
        },
        MeshSdfSettings {
            min_resolution: 0,
            ..ok
        },
        MeshSdfSettings {
            min_resolution: 65,
            ..ok
        },
        MeshSdfSettings {
            max_resolution: 257,
            ..ok
        },
        MeshSdfSettings {
            band_voxels: 0.5,
            ..ok
        },
        MeshSdfSettings {
            band_voxels: 33.0,
            ..ok
        },
        MeshSdfSettings {
            inside_fraction: 1.0,
            ..ok
        },
    ];
    for s in bad_settings {
        assert!(
            matches!(
                bake_mesh_sdf(&positions, &indices, &s),
                Err(BakeError::BadSettings(_))
            ),
            "{s:?}"
        );
    }
    let refused =
        |p: &[[f32; 3]], i: &[u32]| matches!(bake_mesh_sdf(p, i, &ok), Err(BakeError::BadMesh(_)));
    assert!(refused(&positions, &[]));
    assert!(refused(&positions, &indices[..4]));
    assert!(refused(&positions, &[0, 1, 99]));
    assert!(refused(&[[0.0; 3]; 3], &[0, 1, 2]));
    let mut nan = positions.clone();
    nan[0][1] = f32::INFINITY;
    assert!(refused(&nan, &indices));
    // The step refuses bytes that are not a cooked mesh, with a reason.
    let dir = scratch("bad");
    let runner = runner_at(&dir, 1, 0);
    let err = MeshSdfBaker { runner: &runner }
        .bake(b"not a mesh", &ok)
        .unwrap_err();
    assert!(matches!(err, BakeError::Step(_)), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fields_stay_within_the_size_budget() {
    // A sphere at the default cap of 64 cells: a field is a shell of bricks around the
    // surface, so its size grows with the surface over the brick's face, not with the volume.
    // (Two-sided, so no sign rays: the bricks stored are the same either way.)
    let (positions, indices) = icosphere(1.0, 3);
    let mesh = cooked(&positions, &indices);
    let settings = MeshSdfSettings {
        voxels_per_m: 32.0,
        two_sided: true,
        ..MeshSdfSettings::default()
    };
    let sdf = bake_mesh_sdf(&positions, &indices, &settings).unwrap();
    let field = sdf.to_bytes().len();
    let raw = sdf.to_bytes_v1().len();
    println!(
        "sphere: {} triangles, mesh {} B, field {} B, {raw} B raw ({} of {} bricks), {:.1}% of the mesh",
        indices.len() / 3,
        mesh.len(),
        field,
        sdf.brick_count(),
        sdf.index.len(),
        field as f64 / mesh.len() as f64 * 100.0
    );
    assert_eq!(sdf.samples()[0], sdf.bricks[0] * 7 + 1);
    // The shell's bricks: the surface times the band on both sides and a brick's width, over a
    // brick's volume, with room for bricks the shell only clips.
    let brick_m = MESH_SDF_BRICK_CELLS as f32 * sdf.voxel;
    let thickness = 2.0 * sdf.band_voxels * sdf.voxel + 2.0 * brick_m;
    let shell = 4.0 * std::f32::consts::PI * thickness / (brick_m * brick_m * brick_m);
    assert!(
        (sdf.brick_count() as f32) < shell,
        "{} bricks for a shell of {shell}",
        sdf.brick_count()
    );
    assert!((sdf.brick_count() as usize) < sdf.index.len());
    // Raw, the bytes are the header, the index and 512 bytes a stored brick, nothing else;
    // stored (LGT-49), they are a fraction of that.
    assert_eq!(
        raw,
        67 + sdf.index.len() * 4 + sdf.brick_count() as usize * 512
    );
    assert!(field * 4 < raw, "{field} of {raw}");
}
