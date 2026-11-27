//! LGT-29: surface card placement as a cook step. Cards sit on the boxes of the triangles facing
//! their axis, convex meshes are fully covered, the validator's coverage of concave meshes
//! matches the share of their surface no card can see, the cooked bytes are the in-thread
//! placement's on any worker count and pinned, damage never panics, and cards stay within their
//! size budget.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_ddc::{CacheKey, DerivedDataCache, StepRunner};
use euc_lighting::mesh_cards::{CardAxis, MeshCards};
use euc_lighting_bake::{
    place_surface_cards, BakeError, SurfaceCardBaker, SurfaceCardSettings, MAX_COVERAGE_SAMPLES,
};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-cards-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &Path, workers: usize, verify_pct: u32) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
        .with_workers(workers)
        .with_verify_pct(verify_pct)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    a.map(|v| v / l)
}

/// A mesh built from quads, each wound to face the way it is told.
#[derive(Default)]
struct Mesh {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

impl Mesh {
    /// The quad on the plane `p[axis] = at` over `[lo, hi]` of the two other axes, facing
    /// `+axis` when `positive`.
    fn quad(&mut self, axis: usize, at: f32, lo: [f32; 2], hi: [f32; 2], positive: bool) {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let base = self.positions.len() as u32;
        for (a, b) in [
            (lo[0], lo[1]),
            (hi[0], lo[1]),
            (hi[0], hi[1]),
            (lo[0], hi[1]),
        ] {
            let mut p = [0.0f32; 3];
            p[axis] = at;
            p[u] = a;
            p[v] = b;
            self.positions.push(p);
        }
        // (u, v, axis) is right-handed, so counter-clockwise in (u, v) faces +axis.
        let mut quad = [base, base + 1, base + 2, base, base + 2, base + 3];
        if !positive {
            quad.swap(1, 2);
            quad.swap(4, 5);
        }
        let p = &self.positions;
        let n = cross(
            sub(p[quad[1] as usize], p[quad[0] as usize]),
            sub(p[quad[2] as usize], p[quad[0] as usize]),
        );
        assert_eq!(n[axis] > 0.0, positive);
        self.indices.extend(quad);
    }

    /// The box `[min, max]` facing out, without the faces `skip` names (`CardAxis` indices).
    fn cuboid(&mut self, min: [f32; 3], max: [f32; 3], skip: &[CardAxis]) {
        for axis in CardAxis::ALL {
            if skip.contains(&axis) {
                continue;
            }
            let k = axis.component();
            let (u, v) = axis.uv_axes();
            let at = if axis.positive() { max[k] } else { min[k] };
            self.quad(k, at, [min[u], min[v]], [max[u], max[v]], axis.positive());
        }
    }

    fn place(&self, settings: &SurfaceCardSettings) -> MeshCards {
        place_surface_cards(&self.positions, &self.indices, settings).unwrap()
    }

    fn area(&self) -> f32 {
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = t.map(|i| self.positions[i as usize]);
                let c = cross(sub(p[1], p[0]), sub(p[2], p[0]));
                0.5 * dot(c, c).sqrt()
            })
            .sum()
    }
}

/// An icosphere of radius `r`, subdivided `levels` times, wound to face out.
fn icosphere(r: f32, levels: u32) -> Mesh {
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
    Mesh {
        positions: positions.into_iter().map(|p| p.map(|v| v * r)).collect(),
        indices: faces.into_iter().flatten().collect(),
    }
}

/// Two 1 × 0.2 × 1 slabs, one a metre above the other.
fn slabs() -> Mesh {
    let mut m = Mesh::default();
    m.cuboid([0.0, 0.0, 0.0], [1.0, 0.2, 1.0], &[]);
    m.cuboid([0.0, 1.0, 0.0], [1.0, 1.2, 1.0], &[]);
    m
}

/// A unit cup open at the top: walls and floor 0.1 thick, a rim round the top.
fn cup() -> Mesh {
    let mut m = Mesh::default();
    m.cuboid([0.0; 3], [1.0; 3], &[CardAxis::PosY]);
    // The rim at y = 1: x quads (axis 1, u = z, v = x).
    m.quad(1, 1.0, [0.0, 0.0], [0.1, 1.0], true);
    m.quad(1, 1.0, [0.9, 0.0], [1.0, 1.0], true);
    m.quad(1, 1.0, [0.1, 0.0], [0.9, 0.1], true);
    m.quad(1, 1.0, [0.1, 0.9], [0.9, 1.0], true);
    // The inside: the floor and four walls facing in.
    m.quad(1, 0.1, [0.1, 0.1], [0.9, 0.9], true);
    m.quad(0, 0.1, [0.1, 0.1], [1.0, 0.9], true); // axis 0: u = y, v = z
    m.quad(0, 0.9, [0.1, 0.1], [1.0, 0.9], false);
    m.quad(2, 0.1, [0.1, 0.1], [0.9, 1.0], true); // axis 2: u = x, v = y
    m.quad(2, 0.9, [0.1, 0.1], [0.9, 1.0], false);
    m
}

fn cooked(mesh: &Mesh) -> Vec<u8> {
    let ir = MeshIr {
        name: "cards".into(),
        positions: mesh.positions.clone(),
        normals: mesh.positions.iter().map(|_| [0.0, 1.0, 0.0]).collect(),
        indices: mesh.indices.clone(),
        ..MeshIr::default()
    };
    encode_cooked_mesh(&ir).unwrap()
}

/// Stratified samples are well within this of the share they measure.
const SAMPLING: f32 = 0.01;

#[test]
fn a_box_gets_six_full_cards() {
    let mut m = Mesh::default();
    m.cuboid([-0.5, 0.0, -2.0], [0.5, 0.25, 2.0], &[]);
    let cards = m.place(&SurfaceCardSettings::default());
    assert_eq!(cards.coverage, 1.0);
    assert!(!cards.sdf_fallback);
    assert_eq!(cards.cards.len(), 6);
    assert_eq!(cards.mesh_min, [-0.5, 0.0, -2.0]);
    assert_eq!(cards.mesh_max, [0.5, 0.25, 2.0]);
    for (card, axis) in cards.cards.iter().zip(CardAxis::ALL) {
        assert_eq!(card.axis, axis);
        // Each card's box is its face.
        let k = axis.component();
        let face = if axis.positive() {
            cards.mesh_max[k]
        } else {
            cards.mesh_min[k]
        };
        assert_eq!(card.obb_min[k], face);
        assert_eq!(card.obb_max[k], face);
        for o in [(k + 1) % 3, (k + 2) % 3] {
            assert_eq!(card.obb_min[o], cards.mesh_min[o]);
            assert_eq!(card.obb_max[o], cards.mesh_max[o]);
        }
    }
    // 16 texels a metre: 1 m is 16, 0.25 m clamps up to 4, 4 m is 64.
    assert_eq!(cards.card(CardAxis::PosX).unwrap().resolution_log2, [2, 6]); // y, z
    assert_eq!(cards.card(CardAxis::NegY).unwrap().resolution_log2, [6, 4]); // z, x
    assert_eq!(cards.card(CardAxis::PosZ).unwrap().resolution_log2, [4, 2]); // x, y
                                                                             // The texel density follows the setting and the cap holds.
    let fine = m.place(&SurfaceCardSettings {
        texels_per_m: 64.0,
        ..SurfaceCardSettings::default()
    });
    assert_eq!(fine.card(CardAxis::PosX).unwrap().resolution_log2, [4, 7]);
}

#[test]
fn a_sphere_is_fully_covered() {
    let m = icosphere(1.0, 2);
    let cards = m.place(&SurfaceCardSettings::default());
    assert_eq!(cards.cards.len(), 6);
    assert_eq!(cards.coverage, 1.0);
    for card in &cards.cards {
        // A card holds the cap of the sphere nearest its axis: its far side is past the
        // sphere's centre by no more than the facet's slant.
        let k = card.axis.component();
        let depth = card.obb_max[k] - card.obb_min[k];
        assert!(depth > 0.3 && depth < 0.75, "{card:?}");
        assert_eq!(card.resolution_log2, [5, 5]);
    }
}

#[test]
fn stacked_slabs_hide_their_inner_faces() {
    let m = slabs();
    let cards = m.place(&SurfaceCardSettings::default());
    assert_eq!(cards.cards.len(), 6);
    // The top of the lower slab and the bottom of the upper are seen by no card: 2 of 5.6 m².
    let expected = 1.0 - 2.0 / m.area();
    assert!((m.area() - 5.6).abs() < 1e-5);
    assert!(
        (cards.coverage - expected).abs() < SAMPLING,
        "{} against {expected}",
        cards.coverage
    );
    assert!(cards.sdf_fallback);
    // The +Y card spans both tops, so its box reaches down to the lower one.
    let up = cards.card(CardAxis::PosY).unwrap();
    assert_eq!((up.obb_min[1], up.obb_max[1]), (0.2, 1.2));
}

#[test]
fn a_cup_measures_its_hidden_inside() {
    let m = cup();
    assert!((m.area() - 8.88).abs() < 1e-4);
    let cards = m.place(&SurfaceCardSettings::default());
    assert_eq!(cards.cards.len(), 6);
    // Its floor is seen through the open top; its inner walls (4 × 0.8 × 0.9 m²) face each
    // other and are seen by no card.
    let expected = 1.0 - 2.88 / m.area();
    assert!(
        (cards.coverage - expected).abs() < SAMPLING,
        "{} against {expected}",
        cards.coverage
    );
    assert!(cards.sdf_fallback);
    // With the threshold under it, the same cup is not flagged.
    let lenient = m.place(&SurfaceCardSettings {
        min_coverage: 0.6,
        ..SurfaceCardSettings::default()
    });
    assert!(!lenient.sdf_fallback);
    assert_eq!(lenient.coverage, cards.coverage);
}

#[test]
fn an_open_box_and_a_two_sided_quad() {
    let mut open = Mesh::default();
    open.cuboid([-0.5; 3], [0.5; 3], &[CardAxis::PosY]);
    let cards = open.place(&SurfaceCardSettings::default());
    assert_eq!(cards.coverage, 1.0);
    let axes: Vec<CardAxis> = cards.cards.iter().map(|c| c.axis).collect();
    assert_eq!(
        axes,
        [
            CardAxis::PosX,
            CardAxis::NegX,
            CardAxis::NegY,
            CardAxis::PosZ,
            CardAxis::NegZ
        ]
    );

    let mut quad = Mesh::default();
    quad.quad(1, 0.0, [-1.0, -1.0], [1.0, 1.0], true);
    let one = quad.place(&SurfaceCardSettings::default());
    assert_eq!(one.cards.len(), 1);
    assert_eq!(one.cards[0].axis, CardAxis::PosY);
    assert_eq!(one.coverage, 1.0);
    let two = quad.place(&SurfaceCardSettings {
        two_sided: true,
        ..SurfaceCardSettings::default()
    });
    let axes: Vec<CardAxis> = two.cards.iter().map(|c| c.axis).collect();
    assert_eq!(axes, [CardAxis::PosY, CardAxis::NegY]);
    assert_eq!(two.cards[0].obb_min, two.cards[1].obb_min);
    assert_eq!(two.coverage, 1.0);
}

#[test]
fn slivers_get_no_card() {
    // A metre-square floor and a sliver of wall a thousandth of its area.
    let mut m = Mesh::default();
    m.quad(1, 0.0, [0.0, 0.0], [1.0, 1.0], true);
    m.quad(0, 1.0, [0.0, 0.0], [0.01, 0.1], true);
    let cards = m.place(&SurfaceCardSettings::default());
    assert_eq!(cards.cards.len(), 1);
    assert!(
        cards.coverage < 1.0 && cards.coverage > 0.99,
        "{}",
        cards.coverage
    );
    let every = m.place(&SurfaceCardSettings {
        min_card_area: 0.0,
        ..SurfaceCardSettings::default()
    });
    assert_eq!(every.cards.len(), 2);
    assert_eq!(every.coverage, 1.0);
    // A face too oblique to its only card is not covered by it.
    let ramp = Mesh {
        positions: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.1, 0.0]],
        indices: vec![0, 1, 2],
    };
    let steep = ramp.place(&SurfaceCardSettings {
        min_facing: 0.999,
        ..SurfaceCardSettings::default()
    });
    assert_eq!(steep.cards.len(), 1);
    assert_eq!(steep.coverage, 0.0);
    assert!(steep.sdf_fallback);
}

#[test]
fn the_cooked_cards_are_the_placement_on_any_worker_count() {
    let (a, b) = (scratch("a"), scratch("b"));
    let m = cup();
    let mesh = cooked(&m);
    let settings = SurfaceCardSettings::default();
    let expected = m.place(&settings);

    let four = runner_at(&a, 4, 100);
    let first = SurfaceCardBaker { runner: &four }
        .bake(&mesh, &settings)
        .unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.verified, Some(true));
    assert_eq!(first.cards, expected);
    assert_eq!(first.bytes, expected.to_bytes());

    let three = runner_at(&b, 3, 0);
    let other = SurfaceCardBaker { runner: &three }
        .bake(&mesh, &settings)
        .unwrap();
    assert!(!other.cache_hit);
    assert_eq!(other.bytes, first.bytes);
    assert_eq!(other.key, first.key);

    let one = runner_at(&a, 1, 0);
    let hit = SurfaceCardBaker { runner: &one }
        .bake(&mesh, &settings)
        .unwrap();
    assert!(hit.cache_hit);
    assert_eq!(hit.bytes, first.bytes);

    // Every input changes the key.
    let baker = SurfaceCardBaker { runner: &one };
    let changed = [
        SurfaceCardSettings {
            texels_per_m: 8.0,
            ..settings
        },
        SurfaceCardSettings {
            min_resolution_log2: 1,
            ..settings
        },
        SurfaceCardSettings {
            max_resolution_log2: 8,
            ..settings
        },
        SurfaceCardSettings {
            min_card_area: 0.01,
            ..settings
        },
        SurfaceCardSettings {
            min_facing: 0.3,
            ..settings
        },
        SurfaceCardSettings {
            two_sided: true,
            ..settings
        },
        SurfaceCardSettings {
            coverage_samples: 4097,
            ..settings
        },
        SurfaceCardSettings {
            min_coverage: 0.7,
            ..settings
        },
    ];
    for s in changed {
        assert_ne!(baker.key(&mesh, &s), first.key, "{s:?}");
    }
    assert_ne!(baker.key(&cooked(&slabs()), &settings), first.key);

    // Only positions and triangles are read: other normals place the same cards.
    let mut ir = euc_asset_pipeline::decode_cooked_mesh(&mesh).unwrap();
    ir.normals.iter_mut().for_each(|n| *n = [1.0, 0.0, 0.0]);
    let renormaled = encode_cooked_mesh(&ir).unwrap();
    let same = baker.bake(&renormaled, &settings).unwrap();
    assert!(!same.cache_hit);
    assert_eq!(same.bytes, first.bytes);

    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn the_card_bytes_are_pinned() {
    let mut m = icosphere(0.6, 1);
    m.positions.iter_mut().for_each(|p| p[1] *= 1.7);
    m.cuboid([0.7, -0.2, -0.2], [1.1, 0.2, 0.2], &[]);
    let cards = m.place(&SurfaceCardSettings::default());
    let hash = CacheKey::builder("pin", 1)
        .input("cards", &cards.to_bytes())
        .finish();
    assert_eq!(
        hash.to_hex(),
        "e39e6d60b0a2b57a0e3148f68a324c30a88c54c1d7404d9461a4213d5fd87d42",
        "the surface cards' bytes changed: bump SURFACE_CARD_STEP_VERSION and repin"
    );
}

#[test]
fn cards_and_settings_round_trip_and_damage_never_panics() {
    let cards = cup().place(&SurfaceCardSettings::default());
    let bytes = cards.to_bytes();
    assert_eq!(MeshCards::from_bytes(&bytes).unwrap(), cards);
    let settings = SurfaceCardSettings {
        two_sided: true,
        ..SurfaceCardSettings::default()
    };
    let encoded = settings.encode();
    assert_eq!(SurfaceCardSettings::decode(&encoded).unwrap(), settings);
    for cut in 0..encoded.len() {
        assert!(SurfaceCardSettings::decode(&encoded[..cut]).is_err());
    }
    for cut in 0..bytes.len() {
        assert!(MeshCards::from_bytes(&bytes[..cut]).is_err());
    }
    for at in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0xA5;
        let _ = MeshCards::from_bytes(&damaged);
    }
    for at in 0..encoded.len() {
        let mut damaged = encoded.clone();
        damaged[at] ^= 0xA5;
        let _ = SurfaceCardSettings::decode(&damaged);
    }
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert!(SurfaceCardSettings::decode(&trailing).is_err());
}

#[test]
fn bad_meshes_and_settings_are_refused() {
    let m = slabs();
    let ok = SurfaceCardSettings::default();
    let bad_settings = [
        SurfaceCardSettings {
            texels_per_m: 0.0,
            ..ok
        },
        SurfaceCardSettings {
            texels_per_m: f32::INFINITY,
            ..ok
        },
        SurfaceCardSettings {
            min_resolution_log2: 8,
            ..ok
        },
        SurfaceCardSettings {
            max_resolution_log2: 13,
            ..ok
        },
        SurfaceCardSettings {
            min_card_area: 1.0,
            ..ok
        },
        SurfaceCardSettings {
            min_facing: -0.1,
            ..ok
        },
        SurfaceCardSettings {
            coverage_samples: 0,
            ..ok
        },
        SurfaceCardSettings {
            coverage_samples: MAX_COVERAGE_SAMPLES + 1,
            ..ok
        },
        SurfaceCardSettings {
            min_coverage: f32::NAN,
            ..ok
        },
    ];
    for s in bad_settings {
        assert!(
            matches!(
                place_surface_cards(&m.positions, &m.indices, &s),
                Err(BakeError::BadSettings(_))
            ),
            "{s:?}"
        );
    }
    let refused = |p: &[[f32; 3]], i: &[u32]| {
        matches!(place_surface_cards(p, i, &ok), Err(BakeError::BadMesh(_)))
    };
    assert!(refused(&m.positions, &[]));
    assert!(refused(&m.positions, &m.indices[..4]));
    assert!(refused(&m.positions, &[0, 1, 999]));
    assert!(refused(&[[0.0; 3]; 3], &[0, 1, 2]));
    let mut nan = m.positions.clone();
    nan[0][1] = f32::NAN;
    assert!(refused(&nan, &m.indices));
    // The step refuses bytes that are not a cooked mesh, with a reason.
    let dir = scratch("bad");
    let runner = runner_at(&dir, 1, 0);
    let err = SurfaceCardBaker { runner: &runner }
        .bake(b"not a mesh", &ok)
        .unwrap_err();
    assert!(matches!(err, BakeError::Step(_)), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cards_stay_within_the_size_budget() {
    // The bytes are a 36-byte header and 27 bytes a card, at most six cards.
    for m in [cup(), slabs(), icosphere(1.0, 0)] {
        let cards = m.place(&SurfaceCardSettings::default());
        assert_eq!(cards.to_bytes().len(), 36 + 27 * cards.cards.len());
        assert!(cards.to_bytes().len() <= 36 + 27 * 6);
    }
    // Under 2% of a cooked mesh of 1,280 triangles (the spec's budget for fields; a fixed
    // 198 bytes at most, so a prop of a few hundred triangles is over it); texels at the default
    // density stay within six cards at the cap.
    let m = icosphere(1.0, 3);
    let mesh = cooked(&m);
    let cards = m.place(&SurfaceCardSettings::default());
    let share = cards.to_bytes().len() as f64 / mesh.len() as f64;
    println!(
        "sphere: {} triangles, mesh {} B, cards {} B ({:.2}%), {} texels",
        m.indices.len() / 3,
        mesh.len(),
        cards.to_bytes().len(),
        share * 100.0,
        cards.texels()
    );
    assert!(share < 0.02, "{share}");
    assert!(cards.texels() <= 6 * 128 * 128);
}
