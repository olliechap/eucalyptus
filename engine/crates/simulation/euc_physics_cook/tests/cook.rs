//! Collider cooking (PHYS-04 decision, section 10, cook group).

use euc_physics_cook::*;
use euc_physics_format::{decode, CookedShape, DecodeLimits};

/// A closed box mesh from `min` to `max`, outward counter-clockwise triangles.
fn add_box(points: &mut Vec<[f32; 3]>, tris: &mut Vec<[u32; 3]>, min: [f32; 3], max: [f32; 3]) {
    let base = points.len() as u32;
    for i in 0..8 {
        points.push([
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ]);
    }
    let faces = [
        [0, 2, 3, 1], // -z
        [4, 5, 7, 6], // +z
        [0, 1, 5, 4], // -y
        [2, 6, 7, 3], // +y
        [0, 4, 6, 2], // -x
        [1, 3, 7, 5], // +x
    ];
    for f in faces {
        tris.push([base + f[0], base + f[1], base + f[2]]);
        tris.push([base + f[0], base + f[2], base + f[3]]);
    }
}

struct Mesh {
    points: Vec<[f32; 3]>,
    tris: Vec<[u32; 3]>,
}

impl Mesh {
    fn input(&self) -> MeshInput<'_> {
        MeshInput {
            positions: &self.points,
            triangles: &self.tris,
            materials: None,
        }
    }

    fn boxes(boxes: &[([f32; 3], [f32; 3])]) -> Self {
        let (mut points, mut tris) = (Vec::new(), Vec::new());
        for (min, max) in boxes {
            add_box(&mut points, &mut tris, *min, *max);
        }
        Self { points, tris }
    }

    /// A torus around +Y, `major` segments around and `minor` around the tube.
    fn torus(major: u32, minor: u32) -> Self {
        let (r, t) = (1.0f32, 0.35f32);
        let mut points = Vec::new();
        for i in 0..major {
            let a = std::f32::consts::TAU * i as f32 / major as f32;
            for j in 0..minor {
                let b = std::f32::consts::TAU * j as f32 / minor as f32;
                let ring = r + t * b.cos();
                points.push([ring * a.cos(), t * b.sin(), ring * a.sin()]);
            }
        }
        let id = |i: u32, j: u32| (i % major) * minor + j % minor;
        let mut tris = Vec::new();
        for i in 0..major {
            for j in 0..minor {
                let (a, b, c, d) = (id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1));
                tris.push([a, c, b]);
                tris.push([a, d, c]);
            }
        }
        Self { points, tris }
    }
}

fn l_shape() -> Mesh {
    Mesh::boxes(&[
        ([0.0, 0.0, 0.0], [2.0, 0.5, 0.5]),
        ([0.0, 0.5, 0.0], [0.5, 2.0, 0.5]),
    ])
}

fn u_channel() -> Mesh {
    Mesh::boxes(&[
        ([0.0, 0.0, 0.0], [3.2, 0.5, 1.0]),
        ([0.0, 0.5, 0.0], [0.5, 2.0, 1.0]),
        ([2.7, 0.5, 0.0], [3.2, 2.0, 1.0]),
    ])
}

fn decompose(max_hulls: u16) -> ConvexMode {
    ConvexMode::Decompose(DecompositionSettings {
        max_hulls,
        ..DecompositionSettings::default()
    })
}

fn parts(c: &CookedCollider) -> usize {
    match decode(&c.bytes, &DecodeLimits::default()).unwrap().1 {
        CookedShape::Convex(_) => 1,
        CookedShape::Compound(p) => p.len(),
        _ => panic!("not convex"),
    }
}

fn grid(rows: u32, cols: u32) -> Vec<f32> {
    (0..rows * cols)
        // Exact arithmetic only, so the golden holds on every host.
        .map(|i| ((i % cols * 37 + i / cols * 11) % 101) as f32 * 0.02 + (i / cols) as f32 * 0.05)
        .collect()
}

fn field(heights: &[f32], rows: u32, cols: u32) -> HeightfieldInput<'_> {
    HeightfieldInput {
        rows,
        cols,
        heights,
        scale: [10.0, 2.0, 8.0],
        holes: None,
        materials: None,
    }
}

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn cook_twice_identical_bytes() {
    let b = CookBudgets::default();
    let l = l_shape();
    let torus = Mesh::torus(64, 32);
    let heights = grid(17, 9);
    for _ in 0..2 {
        assert_eq!(
            cook_convex(&l.input(), &ConvexMode::Hull, &b).unwrap(),
            cook_convex(&l.input(), &ConvexMode::Hull, &b).unwrap()
        );
        assert_eq!(
            cook_convex(&torus.input(), &decompose(16), &b).unwrap(),
            cook_convex(&torus.input(), &decompose(16), &b).unwrap()
        );
        assert_eq!(
            cook_trimesh(&torus.input(), &b).unwrap(),
            cook_trimesh(&torus.input(), &b).unwrap()
        );
        assert_eq!(
            cook_heightfield(&field(&heights, 17, 9), &b).unwrap(),
            cook_heightfield(&field(&heights, 17, 9), &b).unwrap()
        );
    }
}

#[test]
fn cook_hash_is_blake3_of_bytes() {
    let b = CookBudgets::default();
    let l = l_shape();
    let heights = grid(5, 5);
    for c in [
        cook_convex(&l.input(), &decompose(4), &b).unwrap(),
        cook_trimesh(&l.input(), &b).unwrap(),
        cook_heightfield(&field(&heights, 5, 5), &b).unwrap(),
    ] {
        assert_eq!(c.hash, *blake3::hash(&c.bytes).as_bytes());
        let header = euc_physics_format::read_header(&c.bytes).unwrap();
        assert_eq!(header.kind, c.kind);
        assert_eq!(header.cook_fingerprint, cook_fingerprint(c.kind));
    }
}

/// Triangle-mesh and height-field bytes are the same on every host.
#[test]
fn strict_kinds_match_goldens() {
    let b = CookBudgets::default();
    let u = u_channel();
    let trimesh = cook_trimesh(&u.input(), &b).unwrap();
    let heights = grid(9, 7);
    let field = cook_heightfield(&field(&heights, 9, 7), &b).unwrap();
    assert_eq!(
        (hex(&trimesh.hash), hex(&field.hash)),
        (GOLDEN_TRIMESH.to_string(), GOLDEN_HEIGHTFIELD.to_string())
    );
}

const GOLDEN_TRIMESH: &str = "cf573b0f14ec4df73f1381e3a34d7a39fc875d9d918a22d4b925141cb0f11a60";
const GOLDEN_HEIGHTFIELD: &str = "c4fca486bd0af3f50d775d1f16bb2acc45695540e688bd02d76b3a9ff42fdad0";

/// Convex and compound bytes are pinned on the canonical host's maths only.
#[test]
fn perhost_kinds_match_goldens_on_canonical_math() {
    if hex(&host_math_fingerprint()) != CANONICAL_HOST_MATH {
        println!(
            "skipped: this host's maths ({}) is not the canonical cook host's",
            hex(&host_math_fingerprint())
        );
        return;
    }
    let b = CookBudgets::default();
    let hull = cook_convex(&l_shape().input(), &ConvexMode::Hull, &b).unwrap();
    let compound = cook_convex(&u_channel().input(), &decompose(4), &b).unwrap();
    assert_eq!(
        (hex(&hull.hash), hex(&compound.hash)),
        (GOLDEN_HULL.to_string(), GOLDEN_COMPOUND.to_string())
    );
}

/// The host math of the canonical cook host: the x86-64 Linux (glibc) container the pipeline's
/// release cooks run in, recorded there when PHYS-04 landed.
const CANONICAL_HOST_MATH: &str =
    "24c22cbdf44ebf76351c02fe16def9e636638080b39ce5f0fdce56c8883cf2e4";
const GOLDEN_HULL: &str = "d5cf6d24b3ceda347f049923f5d23e725e1249445b94a281dc63ca0d44bc57cd";
const GOLDEN_COMPOUND: &str = "d4dda667e83036eb727d3df2d8a6cfcce4588157f9748f81c4d50fb57921f710";

#[test]
fn l_shape_decomposes_to_two_parts() {
    let c = cook_convex(&l_shape().input(), &decompose(4), &CookBudgets::default()).unwrap();
    assert_eq!(parts(&c), 2);
    assert_eq!(c.kind, ShapeKind::Compound);
    assert!(
        c.report.hull_volume_ratio >= 1.0 && c.report.hull_volume_ratio <= 1.05,
        "overshoot {}",
        c.report.hull_volume_ratio
    );
}

#[test]
fn u_channel_merges_to_three_parts() {
    let c = cook_convex(&u_channel().input(), &decompose(3), &CookBudgets::default()).unwrap();
    assert_eq!(parts(&c), 3);
    assert!(
        c.report.hull_volume_ratio <= 1.06,
        "overshoot {}",
        c.report.hull_volume_ratio
    );
}

#[test]
fn merge_holds_hull_budget() {
    let torus = Mesh::torus(64, 32);
    let settings = DecompositionSettings {
        max_hulls: 8,
        concavity: 0.0005,
        ..DecompositionSettings::default()
    };
    // parry alone overshoots the request: the merge is what holds the budget.
    let params = parry3d::transformation::vhacd::VHACDParameters {
        concavity: 0.0005,
        max_convex_hulls: 8,
        ..Default::default()
    };
    let points: Vec<_> = torus
        .points
        .iter()
        .map(|p| parry3d::math::Vector::new(p[0], p[1], p[2]))
        .collect();
    let alone =
        parry3d::transformation::vhacd::VHACD::decompose(&params, &points, &torus.tris, false);
    assert!(
        alone.voxel_parts().len() > 8,
        "parry gave {} parts; if it merges on its own now, revisit the cook's merge",
        alone.voxel_parts().len()
    );
    let c = cook_convex(
        &torus.input(),
        &ConvexMode::Decompose(settings),
        &CookBudgets::default(),
    )
    .unwrap();
    assert!(parts(&c) <= 8, "{} parts", parts(&c));
}

#[test]
fn vertex_limit_holds() {
    let torus = Mesh::torus(256, 128);
    assert_eq!(torus.tris.len(), 65_536);
    let c = cook_convex(&torus.input(), &decompose(16), &CookBudgets::default()).unwrap();
    let CookedShape::Compound(hulls) = decode(&c.bytes, &DecodeLimits::default()).unwrap().1 else {
        panic!("a compound");
    };
    for h in &hulls {
        assert!(h.vertices.len() <= 64, "{} vertices", h.vertices.len());
    }
    // The torus's bounding-box diagonal.
    let diagonal = (2.7f32 * 2.7 + 0.7 * 0.7 + 2.7 * 2.7).sqrt();
    assert!(c.report.max_hull_error_m > 0.0);
    assert!(
        c.report.max_hull_error_m <= 0.01 * diagonal,
        "error {} m",
        c.report.max_hull_error_m
    );
}

#[test]
fn one_part_writes_convex_kind() {
    let cube = Mesh::boxes(&[([0.0; 3], [1.0, 2.0, 0.5])]);
    let c = cook_convex(&cube.input(), &decompose(8), &CookBudgets::default()).unwrap();
    assert_eq!(c.kind, ShapeKind::Convex);
    assert_eq!(parts(&c), 1);
}

#[test]
fn budget_rejections_name_rule() {
    let rule = |r: Result<CookedCollider, CookError>| match r {
        Err(CookError::Budget { rule, .. }) => rule,
        other => panic!("not a budget error: {other:?}"),
    };
    let b = CookBudgets::default();
    let l = l_shape();
    // A per-asset hull count over the project's.
    assert_eq!(
        rule(cook_convex(&l.input(), &decompose(40), &b)),
        "max_hulls"
    );
    let tight = CookBudgets {
        max_triangles: 10,
        ..b
    };
    assert_eq!(rule(cook_trimesh(&l.input(), &tight)), "max_triangles");
    let heights = grid(40, 40);
    let tight = CookBudgets {
        max_heightfield_samples: 1_000,
        ..b
    };
    assert_eq!(
        rule(cook_heightfield(&field(&heights, 40, 40), &tight)),
        "max_heightfield_samples"
    );
    // A tiny box far from a big one: a sliver with no neighbour to join.
    let apart = Mesh::boxes(&[
        ([0.0; 3], [4.0, 4.0, 4.0]),
        ([10.0, 0.0, 0.0], [10.2, 0.2, 0.2]),
    ]);
    assert_eq!(
        rule(cook_convex(&apart.input(), &decompose(8), &b)),
        "min_part_volume_fraction"
    );
    // An L of 3 and 0.09 cubic metres against a ratio of 4.
    let uneven = Mesh::boxes(&[
        ([0.0; 3], [3.0, 1.0, 1.0]),
        ([0.0, 1.0, 0.0], [0.3, 2.0, 0.3]),
    ]);
    let tight = CookBudgets {
        max_part_volume_ratio: 4.0,
        ..b
    };
    assert_eq!(
        rule(cook_convex(&uneven.input(), &decompose(8), &tight)),
        "max_part_volume_ratio"
    );
}

#[test]
fn invalid_input_refused() {
    let b = CookBudgets::default();
    let mut nan = l_shape();
    nan.points[3][1] = f32::NAN;
    assert!(matches!(
        cook_convex(&nan.input(), &ConvexMode::Hull, &b),
        Err(CookError::Input(_))
    ));
    let mut out_of_range = l_shape();
    out_of_range.tris[0][2] = 99;
    assert!(matches!(
        cook_trimesh(&out_of_range.input(), &b),
        Err(CookError::Input(_))
    ));
    let flat = Mesh::boxes(&[([0.0; 3], [1.0, 0.0, 1.0])]);
    assert!(matches!(
        cook_convex(&flat.input(), &ConvexMode::Hull, &b),
        Err(CookError::Degenerate(_))
    ));
    let line = Mesh {
        points: vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        tris: vec![[0, 1, 2], [2, 1, 0]],
    };
    assert!(matches!(
        cook_trimesh(&line.input(), &b),
        Err(CookError::Degenerate(_))
    ));
}

#[test]
fn trimesh_keeps_triangle_order_and_materials() {
    let u = u_channel();
    let materials: Vec<u16> = (0..u.tris.len() as u16).rev().collect();
    let input = MeshInput {
        materials: Some(&materials),
        ..u.input()
    };
    let c = cook_trimesh(&input, &CookBudgets::default()).unwrap();
    let CookedShape::TriMesh(m) = decode(&c.bytes, &DecodeLimits::default()).unwrap().1 else {
        panic!("a mesh");
    };
    assert_eq!(m.materials.as_deref(), Some(&materials[..]));
    for (src, out) in u.tris.iter().zip(&m.triangles) {
        assert_eq!(
            src.map(|i| u.points[i as usize]),
            out.map(|i| m.vertices[i as usize])
        );
    }
    // The boxes share 4 corners.
    assert_eq!(c.report.welded, 4);
    assert!(
        (c.report.volume_m3 - 3.1).abs() < 1e-5,
        "{}",
        c.report.volume_m3
    );
}

#[test]
fn degenerate_triangles_dropped_with_materials() {
    let mut u = u_channel();
    // A copy of vertex 0 (welded), a zero-area triangle and a repeated index.
    u.points.push(u.points[0]);
    let copy = u.points.len() as u32 - 1;
    u.tris.insert(1, [0, 1, 1]);
    u.tris.insert(3, [copy, 0, 2]);
    let materials: Vec<u16> = (0..u.tris.len() as u16).collect();
    let input = MeshInput {
        materials: Some(&materials),
        ..u.input()
    };
    let c = cook_trimesh(&input, &CookBudgets::default()).unwrap();
    assert_eq!(c.report.degenerate_removed, 2);
    assert_eq!(c.report.welded, 5, "the 4 shared corners and the copy");
    let CookedShape::TriMesh(m) = decode(&c.bytes, &DecodeLimits::default()).unwrap().1 else {
        panic!("a mesh");
    };
    let kept: Vec<u16> = materials
        .iter()
        .copied()
        .filter(|m| *m != 1 && *m != 3)
        .collect();
    assert_eq!(m.materials.unwrap(), kept);
}

#[test]
fn heightfield_error_within_half_step() {
    let heights = grid(33, 17);
    let holes: Vec<bool> = (0..32 * 16).map(|i| i % 7 == 0).collect();
    let input = HeightfieldInput {
        holes: Some(&holes),
        ..field(&heights, 33, 17)
    };
    let c = cook_heightfield(&input, &CookBudgets::default()).unwrap();
    let CookedShape::HeightField(f) = decode(&c.bytes, &DecodeLimits::default()).unwrap().1 else {
        panic!("a height field");
    };
    let mut worst = 0.0f32;
    for row in 0..33 {
        for col in 0..17 {
            let q = f.heights[(row * 17 + col) as usize];
            let h = f.height(row, col);
            assert_eq!(
                h.to_bits(),
                (f.height_min + q as f32 * f.height_step).to_bits()
            );
            worst = worst.max((h - heights[(row * 17 + col) as usize]).abs());
        }
    }
    // Half a step, plus the f32 rounding of heights this large.
    let largest = heights.iter().fold(0.0f32, |m, h| m.max(h.abs()));
    assert!(
        worst <= f.height_step * 0.5 + 2.0 * f32::EPSILON * largest,
        "{worst} against step {}",
        f.height_step
    );
    assert!((c.report.max_height_error_m - worst * 2.0).abs() <= 1e-9);
    for (i, hole) in holes.iter().enumerate() {
        assert_eq!(f.is_hole(i as u32 / 16, i as u32 % 16), *hole);
    }
}

#[test]
fn parallel_cooks_match_serial() {
    let meshes: Vec<Mesh> = (0..8)
        .map(|k| {
            let s = 1.0 + k as f32 * 0.25;
            Mesh::boxes(&[
                ([0.0; 3], [2.0 * s, 0.5, 0.5]),
                ([0.0, 0.5, 0.0], [0.5, 2.0 * s, 0.5]),
            ])
        })
        .collect();
    let b = CookBudgets::default();
    let serial: Vec<_> = meshes
        .iter()
        .map(|m| cook_convex(&m.input(), &decompose(4), &b).unwrap().bytes)
        .collect();
    let parallel: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = meshes
            .iter()
            .map(|m| scope.spawn(move || cook_convex(&m.input(), &decompose(4), &b).unwrap().bytes))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(serial, parallel);
}

#[test]
fn determinism_classes() {
    assert_eq!(determinism(ShapeKind::Convex), CookDeterminism::PerHost);
    assert_eq!(determinism(ShapeKind::Compound), CookDeterminism::PerHost);
    assert_eq!(determinism(ShapeKind::TriMesh), CookDeterminism::Strict);
    assert_eq!(determinism(ShapeKind::HeightField), CookDeterminism::Strict);
    let fps: Vec<_> = ShapeKind::ALL
        .iter()
        .map(|k| cook_fingerprint(*k))
        .collect();
    for (i, a) in fps.iter().enumerate() {
        assert!(
            fps[i + 1..].iter().all(|b| b != a),
            "fingerprints differ by kind"
        );
    }
}

#[test]
fn host_math_fingerprint_stable_in_process() {
    assert_eq!(host_math_fingerprint(), host_math_fingerprint());
    assert_eq!(HOST_MATH_FUNCTIONS, ["f32::acos", "f32::cos"]);
}

#[test]
fn parry_version_matches_workspace_pin() {
    let manifest = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Cargo.toml"),
    )
    .unwrap();
    let line = manifest
        .lines()
        .find(|l| l.starts_with("parry3d = "))
        .expect("the workspace pins parry3d");
    assert!(
        line.contains(&format!("\"={PARRY_VERSION}\"")),
        "workspace: {line}"
    );
    assert!(line.contains("enhanced-determinism"));
    assert!(!line.contains("parallel") && !line.contains("simd8"));
}

#[test]
fn a_hull_over_the_cap_is_refused_alone_or_as_a_part() {
    // PHYS-24 (`reviews/phys24-plan-review.md`, Addendum 3, T5 and T8): contacts against a hull
    // whose largest half-extent is over 10 m are not exact, so the cooker refuses it.
    let b = CookBudgets::default();
    let at = Mesh::boxes(&[([-10.0, 0.0, -1.0], [10.0, 2.0, 1.0])]);
    cook_convex(&at.input(), &ConvexMode::Hull, &b).unwrap();
    let over = Mesh::boxes(&[([-10.5, 0.0, -1.0], [10.5, 2.0, 1.0])]);
    let err = cook_convex(&over.input(), &ConvexMode::Hull, &b).unwrap_err();
    assert!(matches!(err, CookError::HullTooLarge(_)), "{err}");
    assert!(
        err.to_string()
            .contains("half-extent 10.5 m is over the 10 m cap"),
        "{err}"
    );
    // A decomposition whose one part is over the cap.
    let parts = Mesh::boxes(&[
        ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([0.0, 5.0, -12.0], [1.0, 6.0, 12.0]),
    ]);
    let err = cook_convex(&parts.input(), &decompose(8), &b).unwrap_err();
    assert!(err.to_string().contains("part "), "{err}");
    // A triangle mesh is not a hull and is not capped here (PHYS-24's composite rebase).
    let floor = Mesh::boxes(&[([-200.0, -1.0, -200.0], [200.0, 0.0, 200.0])]);
    cook_trimesh(&floor.input(), &b).unwrap();
}

#[test]
fn a_triangle_over_the_cap_is_refused_in_a_mesh_and_a_height_field() {
    // PHYS-29 (`reviews/phys29-plan-review.md`, D5): every measured row up to 2 km of edge is
    // exact once triangles are cut to the query, so the cooker refuses a triangle whose longest
    // edge is over half of that, 1 km, naming it.
    let b = CookBudgets::default();
    let square = |s: f32| Mesh {
        points: vec![[0.0, 0.0, 0.0], [s, 0.0, 0.0], [s, 0.0, s], [0.0, 0.0, s]],
        tris: vec![[0, 2, 1], [0, 3, 2]],
    };
    // A 700 m square's diagonal is 989.9 m; an 800 m square's is 1131.4 m.
    cook_trimesh(&square(700.0).input(), &b).unwrap();
    let err = cook_trimesh(&square(800.0).input(), &b).unwrap_err();
    assert!(matches!(err, CookError::TriangleTooLarge(_)), "{err}");
    assert!(
        err.to_string()
            .starts_with("size: triangle 0: longest edge 1131.37")
            && err.to_string().contains("m is over the 1000 m cap"),
        "{err}"
    );
    // A height field: by the cell's triangles, height included, holes skipped.
    let mut heights = vec![0.0f32; 9];
    let hf = |heights: &[f32], cell: f32, holes: Option<&[bool]>| {
        let mut f = field(heights, 3, 3);
        f.scale = [2.0 * cell, 1.0, 2.0 * cell];
        f.holes = holes;
        cook_heightfield(&f, &b)
    };
    hf(&heights, 700.0, None).unwrap();
    let err = hf(&heights, 750.0, None).unwrap_err();
    assert!(
        err.to_string()
            .starts_with("size: height field cell (row 0, column 0): longest edge 1060.66"),
        "{err}"
    );
    hf(&heights, 750.0, Some(&[true; 4])).unwrap();
    // Sample (row 2, column 1) 500 m up: the diagonal of cell (1, 1) runs from it to sample
    // (1, 2), 1109.05 m; cell (1, 0)'s edges to it are 860 m.
    heights[2 * 3 + 1] = 500.0;
    let err = hf(&heights, 700.0, None).unwrap_err();
    assert!(
        err.to_string()
            .starts_with("size: height field cell (row 1, column 1): longest edge 1109.05"),
        "{err}"
    );
}

#[test]
fn a_vertex_budget_below_eight_is_refused_and_eight_holds() {
    // 3,000 vertices on one convex-ish part.
    let torus = Mesh::torus(60, 50);
    assert_eq!(torus.points.len(), 3_000);
    for limit in 4..8 {
        let tight = CookBudgets {
            max_hull_vertices: limit,
            ..CookBudgets::default()
        };
        match cook_convex(&torus.input(), &decompose(1), &tight) {
            Err(CookError::Input(why)) => assert!(why.contains("8 to 255"), "{why}"),
            other => panic!("limit {limit}: {other:?}"),
        }
    }
    let eight = CookBudgets {
        max_hull_vertices: 8,
        ..CookBudgets::default()
    };
    let c = cook_convex(&torus.input(), &decompose(1), &eight).unwrap();
    let CookedShape::Compound(hulls) = decode(&c.bytes, &DecodeLimits::default()).unwrap().1 else {
        let CookedShape::Convex(h) = decode(&c.bytes, &DecodeLimits::default()).unwrap().1 else {
            panic!("a hull");
        };
        assert!(h.vertices.len() <= 8, "{} vertices", h.vertices.len());
        return;
    };
    for h in &hulls {
        assert!(h.vertices.len() <= 8, "{} vertices", h.vertices.len());
    }
}
