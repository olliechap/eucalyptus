//! The cluster hierarchy's gates (GEOM-06): every cut is watertight, errors and bounds grow up
//! the levels, the build is deterministic, and the recorded error tracks the real deviation.
//! The meshes are generated here; no file is read.

use std::collections::BTreeMap;

use euc_geometry_build::{
    build_cluster_mesh, BuildStats, ClusterBuildSettings, ClusterMesh, Cut, GeometryBuildError,
    Section, SourceMesh,
};
use euc_geometry_format::{decode, encode};

/// A small seeded generator, so every run draws the same cuts.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32) / (1u64 << 24) as f32
    }
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    [v[0] / l, v[1] / l, v[2] / l]
}

/// A closed surface over a `rings` by `segments` grid that wraps both ways: a torus, bumped
/// by `bump` so it is not all one curvature. With `seam`, the vertices along one meridian are
/// doubled (one copy for each side, with their own uv), as a texture seam is.
fn torus(rings: u32, segments: u32, bump: f32, seam: bool) -> SourceMesh {
    let mut mesh = SourceMesh::default();
    let columns = if seam { segments + 1 } else { segments };
    for r in 0..rings {
        for s in 0..columns {
            let (u, v) = (
                r as f32 / rings as f32 * std::f32::consts::TAU,
                // The seam's second copy is the first column again, bit for bit.
                (s % segments) as f32 / segments as f32 * std::f32::consts::TAU,
            );
            let wobble = 1.0 + bump * ((3.0 * u).sin() * (5.0 * v).cos());
            let tube = 0.35 * wobble;
            let ring = 1.0 + tube * v.cos();
            let p = [ring * u.cos(), tube * v.sin(), ring * u.sin()];
            let centre = [u.cos(), 0.0, u.sin()];
            mesh.positions.push(p);
            mesh.normals
                .push(normalize([p[0] - centre[0], p[1], p[2] - centre[2]]));
            mesh.uv0
                .push([r as f32 / rings as f32, s as f32 / segments as f32]);
        }
    }
    let at = |r: u32, s: u32| (r % rings) * columns + if seam { s } else { s % segments };
    for r in 0..rings {
        for s in 0..segments {
            let (a, b, c, d) = (at(r, s), at(r + 1, s), at(r + 1, s + 1), at(r, s + 1));
            mesh.indices.extend([a, b, c, a, c, d]);
        }
    }
    mesh
}

/// A flat grid with a ripple: an open mesh with a border.
fn sheet(side: u32) -> SourceMesh {
    let mut mesh = SourceMesh::default();
    for y in 0..=side {
        for x in 0..=side {
            let (fx, fy) = (x as f32 / side as f32, y as f32 / side as f32);
            mesh.positions
                .push([fx, 0.05 * (9.0 * fx).sin() * (7.0 * fy).cos(), fy]);
        }
    }
    let at = |x: u32, y: u32| y * (side + 1) + x;
    for y in 0..side {
        for x in 0..side {
            let (a, b, c, d) = (at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1));
            mesh.indices.extend([a, c, b, a, d, c]);
        }
    }
    mesh
}

fn build(mesh: &SourceMesh) -> (ClusterMesh, BuildStats) {
    build_cluster_mesh(mesh, &ClusterBuildSettings::default()).expect("build")
}

/// Vertex to a number shared by every vertex at the same position.
fn weld(positions: &[[f32; 3]]) -> Vec<u32> {
    let mut first: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    positions
        .iter()
        .enumerate()
        .map(|(i, p)| *first.entry(p.map(f32::to_bits)).or_insert(i as u32))
        .collect()
}

/// How many times each directed edge is used, by welded position.
fn edges(indices: &[u32], weld: &[u32]) -> BTreeMap<(u32, u32), i32> {
    let mut out = BTreeMap::new();
    for tri in indices.as_chunks::<3>().0 {
        let t = [0, 1, 2].map(|i| weld[tri[i] as usize]);
        for i in 0..3 {
            *out.entry((t[i], t[(i + 1) % 3])).or_insert(0) += 1;
        }
    }
    out
}

/// A closed surface: every edge is used once each way, and no triangle is degenerate.
fn assert_watertight(indices: &[u32], weld: &[u32], what: &str) {
    assert!(!indices.is_empty(), "{what}: an empty cut");
    for tri in indices.as_chunks::<3>().0 {
        let t = [0, 1, 2].map(|i| weld[tri[i] as usize]);
        assert!(
            t[0] != t[1] && t[1] != t[2] && t[0] != t[2],
            "{what}: a degenerate triangle"
        );
    }
    let used = edges(indices, weld);
    for ((a, b), count) in &used {
        assert_eq!(*count, 1, "{what}: edge {a}->{b} is used {count} times");
        assert_eq!(
            used.get(&(*b, *a)),
            Some(&1),
            "{what}: edge {a}->{b} has no partner, so the cut has a crack"
        );
    }
}

/// Cuts to try on a mesh: every distinct error threshold, and seeded points of view.
fn cuts(mesh: &ClusterMesh, views: usize, seed: u64) -> Vec<Cut> {
    let mut errors: Vec<f32> = mesh
        .clusters
        .iter()
        .flat_map(|c| [c.error, c.parent_error])
        .filter(|e| e.is_finite())
        .collect();
    errors.sort_by(f32::total_cmp);
    errors.dedup();
    let mut out: Vec<Cut> = errors.iter().map(|e| Cut::Error(*e)).collect();
    // Between thresholds too.
    out.extend(errors.windows(2).map(|w| Cut::Error(0.5 * (w[0] + w[1]))));
    out.push(Cut::Error(f32::MAX));
    let mut rng = Lcg(seed);
    for _ in 0..views {
        // From inside the mesh to far outside it, with allowances from tight to loose.
        let reach = 0.2 + 12.0 * rng.next().powi(2);
        let eye = [0, 1, 2].map(|_| (rng.next() * 2.0 - 1.0) * reach);
        let error_per_distance = 0.0005 * 400.0f32.powf(rng.next());
        out.push(Cut::View {
            eye,
            error_per_distance,
        });
    }
    out
}

#[test]
fn level_zero_is_the_source_mesh() {
    let source = torus(96, 48, 0.2, false);
    let (mesh, stats) = build(&source);
    assert_eq!(stats.source_triangles as usize, source.indices.len() / 3);
    assert_eq!(mesh.positions, source.positions);
    assert_eq!(mesh.normals, source.normals);
    // No error allowed: exactly the source's triangles, each once.
    let cut = mesh.cut_indices(&Cut::Error(0.0));
    let key = |tri: &[u32; 3]| {
        let mut t = *tri;
        let low = (0..3).min_by_key(|i| t[*i]).unwrap();
        t.rotate_left(low);
        t
    };
    let mut ours: Vec<[u32; 3]> = cut.as_chunks::<3>().0.iter().map(key).collect();
    let mut theirs: Vec<[u32; 3]> = source.indices.as_chunks::<3>().0.iter().map(key).collect();
    ours.sort_unstable();
    theirs.sort_unstable();
    assert_eq!(ours, theirs);
    // Every cluster is within its limits.
    let settings = ClusterBuildSettings::default();
    for (n, c) in mesh.clusters.iter().enumerate() {
        assert!(c.triangle_count() <= settings.max_triangles, "cluster {n}");
        let mut vertices: Vec<u32> = mesh.triangles(n).to_vec();
        vertices.sort_unstable();
        vertices.dedup();
        assert!(
            vertices.len() <= settings.max_vertices as usize,
            "cluster {n}"
        );
        // Its culling sphere holds its vertices.
        for v in vertices {
            let p = mesh.positions[v as usize];
            let d = (0..3)
                .map(|i| (p[i] - c.bounds.center[i]).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!(d <= c.bounds.radius * 1.0001 + 1e-6, "cluster {n}");
        }
    }
}

#[test]
fn the_hierarchy_halves_up_to_a_few_clusters() {
    let source = torus(128, 64, 0.2, false);
    let (mesh, stats) = build(&source);
    // 16,384 triangles are 128 or more clusters at level 0, and each level has about half
    // the triangles of the one before.
    assert!(stats.levels >= 6, "{stats:?}");
    assert!(stats.stuck_groups == 0, "{stats:?}");
    let mut per_level = vec![0u32; stats.levels as usize];
    for c in &mesh.clusters {
        per_level[c.level as usize] += c.triangle_count();
    }
    for pair in per_level.windows(2) {
        let ratio = pair[1] as f32 / pair[0] as f32;
        assert!((0.35..0.75).contains(&ratio), "{per_level:?}");
    }
    // The coarsest whole mesh is a small share of the source.
    assert!(
        stats.coarsest_triangles * 20 < stats.source_triangles,
        "{stats:?}"
    );
    assert_eq!(
        mesh.coarsest_indices().len() as u32,
        stats.coarsest_triangles * 3
    );
    assert!(stats.max_error > 0.0 && stats.max_error < 0.5, "{stats:?}");
}

#[test]
fn errors_and_bounds_grow_from_child_to_parent() {
    for source in [torus(96, 48, 0.3, false), sheet(100)] {
        let (mesh, _) = build(&source);
        mesh.validate().expect("valid");
        for (n, c) in mesh.clusters.iter().enumerate() {
            assert!(c.parent_error >= c.error, "cluster {n}");
            if c.level == 0 {
                assert_eq!(c.error, 0.0);
            } else {
                assert!(
                    c.error > 0.0,
                    "cluster {n}: a simplified cluster has an error"
                );
            }
            if !c.is_root() {
                assert!(c.parent_bounds.contains(&c.lod_bounds), "cluster {n}");
                assert!(c.parent_error > 0.0);
            }
        }
        // Clusters made from one group share their error and sphere, so the group is replaced
        // whole: the parents' numbers are some children's parent numbers.
        let parents: Vec<(u32, [u32; 4])> = mesh
            .clusters
            .iter()
            .filter(|c| !c.is_root())
            .map(|c| {
                let b = c.parent_bounds;
                (
                    c.parent_error.to_bits(),
                    [b.center[0], b.center[1], b.center[2], b.radius].map(f32::to_bits),
                )
            })
            .collect();
        for c in mesh.clusters.iter().filter(|c| c.level > 0) {
            let b = c.lod_bounds;
            let mine = (
                c.error.to_bits(),
                [b.center[0], b.center[1], b.center[2], b.radius].map(f32::to_bits),
            );
            assert!(parents.contains(&mine));
        }
    }
}

#[test]
fn every_cut_of_a_closed_mesh_is_watertight() {
    // The property the whole design rests on. Three closed meshes, every error threshold of
    // each, and 300 seeded points of view each.
    let meshes = [
        ("torus", torus(96, 48, 0.0, false)),
        ("bumpy torus", torus(120, 60, 0.35, false)),
        ("small torus", torus(40, 20, 0.2, false)),
    ];
    let mut tried = 0;
    let mut mixed = 0;
    for (name, source) in meshes {
        let (mesh, stats) = build(&source);
        let weld = weld(&mesh.positions);
        assert_watertight(&source.indices, &weld, name);
        for (n, cut) in cuts(&mesh, 300, 7).iter().enumerate() {
            let selected = mesh.select(cut);
            let indices = mesh.cut_indices(cut);
            assert_watertight(&indices, &weld, &format!("{name}, cut {n} ({cut:?})"));
            tried += 1;
            // Count the cuts that mix levels: those are the ones locked boundaries are for.
            let mut levels: Vec<u16> = selected
                .iter()
                .map(|c| mesh.clusters[*c as usize].level)
                .collect();
            levels.sort_unstable();
            levels.dedup();
            if levels.len() > 1 {
                mixed += 1;
            }
        }
        assert!(stats.levels >= 4, "{name}: {stats:?}");
    }
    assert!(tried > 900, "{tried} cuts");
    assert!(mixed > 300, "only {mixed} of {tried} cuts mixed levels");
}

#[test]
fn a_seam_in_the_attributes_does_not_crack() {
    // The same torus with one meridian's vertices doubled, as a uv seam is: the two sides
    // share positions and nothing else.
    let source = torus(96, 48, 0.2, true);
    assert!(source.positions.len() > 96 * 48);
    let (mesh, stats) = build(&source);
    assert!(stats.levels >= 5, "{stats:?}");
    let weld = weld(&mesh.positions);
    for (n, cut) in cuts(&mesh, 200, 11).iter().enumerate() {
        assert_watertight(&mesh.cut_indices(cut), &weld, &format!("cut {n} ({cut:?})"));
    }
}

#[test]
fn an_open_mesh_keeps_its_border_closed_to_new_holes() {
    // A sheet has a border, so edges on it have no partner. A cut must not add any other
    // unpartnered edge: every such edge lies on the sheet's border.
    let side = 100u32;
    let source = sheet(side);
    let (mesh, stats) = build(&source);
    assert!(stats.levels >= 5, "{stats:?}");
    let weld = weld(&mesh.positions);
    let on_border = |v: u32| {
        let p = mesh.positions[v as usize];
        p[0] == 0.0 || p[0] == 1.0 || p[2] == 0.0 || p[2] == 1.0
    };
    for (n, cut) in cuts(&mesh, 150, 3).iter().enumerate() {
        let used = edges(&mesh.cut_indices(cut), &weld);
        for ((a, b), count) in &used {
            assert_eq!(*count, 1, "cut {n}: edge {a}->{b} used twice");
            if !used.contains_key(&(*b, *a)) {
                assert!(
                    on_border(*a) && on_border(*b),
                    "cut {n} ({cut:?}): a hole inside the sheet at {a}->{b}"
                );
            }
        }
    }
}

#[test]
fn sections_are_built_apart_and_stay_joined() {
    // The torus split into two materials half way round.
    let mut source = torus(96, 48, 0.2, false);
    let half = (source.indices.len() / 2 / 3 * 3) as u32;
    source.sections = vec![
        Section {
            first_index: 0,
            index_count: half,
        },
        Section {
            first_index: half,
            index_count: source.indices.len() as u32 - half,
        },
    ];
    let (mesh, stats) = build(&source);
    assert_eq!(mesh.section_count, 2);
    assert!(stats.roots >= 2, "one root or more a section: {stats:?}");
    // Each cluster's triangles come from its own section's part of the source.
    let section_of = |tri: &[u32; 3]| -> Vec<u16> {
        // A level-0 triangle is a source triangle; find which half holds it.
        let key = |t: &[u32; 3]| {
            let mut k = *t;
            k.sort_unstable();
            k
        };
        let want = key(tri);
        source
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, t)| key(t) == want)
            .map(|(i, _)| u16::from(i as u32 * 3 >= half))
            .collect()
    };
    for (n, c) in mesh
        .clusters
        .iter()
        .enumerate()
        .filter(|(_, c)| c.level == 0)
    {
        let first = mesh.triangles(n).as_chunks::<3>().0[0];
        assert_eq!(section_of(&first), vec![c.section], "cluster {n}");
    }
    // And the two sections still meet without a crack in every cut.
    let weld = weld(&mesh.positions);
    for (n, cut) in cuts(&mesh, 150, 5).iter().enumerate() {
        assert_watertight(&mesh.cut_indices(cut), &weld, &format!("cut {n} ({cut:?})"));
    }
}

#[test]
fn the_build_is_deterministic_and_round_trips() {
    let source = torus(96, 48, 0.25, true);
    let (first, stats) = build(&source);
    let (second, again) = build(&source);
    let bytes = encode(&first);
    assert_eq!(bytes, encode(&second), "the same mesh gives the same bytes");
    assert_eq!(stats, again);
    assert_eq!(decode(&bytes).expect("decode"), first);
    // A different setting gives a different hierarchy.
    let coarse = ClusterBuildSettings {
        max_triangles: 64,
        max_vertices: 64,
        ..ClusterBuildSettings::default()
    };
    let (small, _) = build_cluster_mesh(&source, &coarse).unwrap();
    assert!(small.clusters.len() > first.clusters.len());
    assert!(small.clusters.iter().all(|c| c.triangle_count() <= 64));
    // A level cap stops early and leaves more roots.
    let capped = ClusterBuildSettings {
        max_levels: Some(2),
        ..ClusterBuildSettings::default()
    };
    let (two, two_stats) = build_cluster_mesh(&source, &capped).unwrap();
    assert_eq!(two_stats.levels, 3);
    assert!(two_stats.roots > stats.roots);
    let weld = weld(&two.positions);
    assert_watertight(
        &two.coarsest_indices(),
        &weld,
        "the capped mesh's coarsest cut",
    );
}

/// The distance from `p` to triangle `(a, b, c)`.
fn point_triangle(p: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let sub = |x: [f32; 3], y: [f32; 3]| [x[0] - y[0], x[1] - y[1], x[2] - y[2]];
    let dot = |x: [f32; 3], y: [f32; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let at = |v: f32, w: f32| {
        let q = [0, 1, 2].map(|i| a[i] + ab[i] * v + ac[i] * w);
        let d = sub(p, q);
        dot(d, d).sqrt()
    };
    if d1 <= 0.0 && d2 <= 0.0 {
        return at(0.0, 0.0);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return at(1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return at(d1 / (d1 - d3), 0.0);
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return at(0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return at(0.0, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return at(1.0 - w, w);
    }
    let denom = 1.0 / (va + vb + vc);
    at(vb * denom, vc * denom)
}

// Measured: the worst deviation of a source vertex from a cut is 1.25, 0.99 and 0.67 times the
// error the cut allowed, from the finest of the three cuts to the coarsest.
const DEVIATION_OVER_ERROR: f32 = 2.5;

#[test]
fn the_recorded_error_tracks_the_real_deviation() {
    // A smooth torus without attributes, so the error is distance alone.
    let mut source = torus(64, 32, 0.0, false);
    source.normals.clear();
    source.uv0.clear();
    let (mesh, stats) = build(&source);
    let mut thresholds: Vec<f32> = mesh
        .clusters
        .iter()
        .map(|c| c.error)
        .filter(|e| *e > 0.0)
        .collect();
    thresholds.sort_by(f32::total_cmp);
    thresholds.dedup();
    assert!(thresholds.len() >= 4, "{stats:?}");
    let mut last_triangles = usize::MAX;
    let mut last_deviation = 0.0f32;
    // A few thresholds from fine to coarse: the triangle count falls and the deviation rises,
    // and the deviation stays within a small multiple of what was allowed.
    for threshold in [
        thresholds[thresholds.len() / 4],
        thresholds[thresholds.len() / 2],
        thresholds[thresholds.len() - 1],
    ] {
        let cut = mesh.cut_indices(&Cut::Error(threshold));
        let triangles: Vec<[[f32; 3]; 3]> = cut
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| [0, 1, 2].map(|i| mesh.positions[t[i] as usize]))
            .collect();
        let deviation = source
            .positions
            .iter()
            .map(|p| {
                triangles
                    .iter()
                    .map(|t| point_triangle(*p, t[0], t[1], t[2]))
                    .fold(f32::MAX, f32::min)
            })
            .fold(0.0f32, f32::max);
        assert!(
            deviation <= threshold * DEVIATION_OVER_ERROR,
            "allowed {threshold}, measured {deviation}"
        );
        assert!(
            triangles.len() < last_triangles,
            "{} triangles",
            triangles.len()
        );
        assert!(
            deviation >= last_deviation * 0.5,
            "{deviation} after {last_deviation}"
        );
        last_triangles = triangles.len();
        last_deviation = deviation;
    }
    // The coarsest cut is still the torus: no source vertex is further from it than a
    // fraction of the tube's radius.
    assert!(last_deviation < 0.35 * 0.6, "{last_deviation}");
}

#[test]
fn bad_meshes_and_settings_are_refused() {
    let good = torus(8, 8, 0.0, false);
    let settings = ClusterBuildSettings::default();
    let input = |change: fn(&mut SourceMesh)| {
        let mut mesh = torus(8, 8, 0.0, false);
        change(&mut mesh);
        matches!(
            build_cluster_mesh(&mesh, &ClusterBuildSettings::default()),
            Err(GeometryBuildError::Input(_))
        )
    };
    assert!(build_cluster_mesh(&good, &settings).is_ok());
    assert!(input(|m| m.indices.clear()));
    assert!(input(|m| m.positions.clear()));
    assert!(input(|m| {
        m.indices.pop();
    }));
    assert!(input(|m| m.indices[0] = 10_000));
    assert!(input(|m| {
        m.normals.pop();
    }));
    assert!(input(|m| {
        m.uv0.pop();
    }));
    assert!(input(|m| m.positions[3][0] = f32::NAN));
    assert!(input(|m| {
        m.sections = vec![Section {
            first_index: 3,
            index_count: 3,
        }]
    }));
    assert!(input(|m| {
        m.sections = vec![Section {
            first_index: 0,
            index_count: 6,
        }]
    }));
    let bad = |change: fn(&mut ClusterBuildSettings)| {
        let mut s = ClusterBuildSettings::default();
        change(&mut s);
        matches!(
            build_cluster_mesh(&torus(8, 8, 0.0, false), &s),
            Err(GeometryBuildError::Settings(_))
        )
    };
    assert!(bad(|s| s.max_triangles = 130));
    assert!(bad(|s| s.max_triangles = 1024));
    assert!(bad(|s| s.max_vertices = 300));
    assert!(bad(|s| s.group_size = 1));
    assert!(bad(|s| s.simplify_ratio = 1.0));
    assert!(bad(|s| s.stuck_ratio = 0.4));
    assert!(bad(|s| s.normal_weight = -1.0));
    // A single triangle is one cluster and its own root.
    let one = SourceMesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        indices: vec![0, 1, 2],
        ..SourceMesh::default()
    };
    let (mesh, stats) = build_cluster_mesh(&one, &settings).unwrap();
    assert_eq!((mesh.clusters.len(), stats.levels, stats.roots), (1, 1, 1));
    assert_eq!(mesh.coarsest_indices(), vec![0, 1, 2]);
}
