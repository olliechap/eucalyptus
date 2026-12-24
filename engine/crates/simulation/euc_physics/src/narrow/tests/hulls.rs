//! Building a hull's faces.

use super::super::hull::HullError;
use super::*;

#[test]
fn a_boxs_triangles_merge_into_six_faces() {
    let (corners, triangles) = box_mesh(vec3(0.5, 2.0, 1.0));
    let hull = Hull::new(&corners, &triangles).unwrap();
    assert_eq!(hull.faces.len(), 6);
    let mut uses = std::collections::BTreeMap::<u16, usize>::new();
    for (i, f) in hull.faces.iter().enumerate() {
        assert_eq!(f.count, 4);
        let ring: Vec<V> = hull
            .ring(i)
            .iter()
            .map(|(v, _)| V::of(hull.vertices[usize::from(*v)]))
            .collect();
        // Counter-clockwise from outside.
        let turn = (ring[1] - ring[0]).cross(ring[2] - ring[1]);
        assert!(turn.dot(f.normal) > 0.0 && f.normal.dot(ring[0]) > 0.0);
        for (_, e) in hull.ring(i) {
            *uses.entry(*e).or_default() += 1;
        }
    }
    assert_eq!(uses.len(), 12);
    assert!(uses.values().all(|n| *n == 2), "each edge has two sides");
}

#[test]
fn turned_and_rounded_corners_still_merge() {
    let mut rng = Rng::stream(5, StreamId(0));
    for _ in 0..200 {
        let (corners, triangles) = box_mesh(vec3(3.0, 0.2, 5.0));
        let q = Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU));
        let turned: Vec<Vec3> = corners.iter().map(|p| q.rotate(*p)).collect();
        assert_eq!(Hull::new(&turned, &triangles).unwrap().faces.len(), 6);
    }
}

#[test]
fn bad_hulls_are_refused() {
    let (corners, triangles) = box_mesh(vec3(1.0, 1.0, 1.0));
    let build = |c: &[Vec3], t: &[[u16; 3]]| Hull::new(c, t).unwrap_err();
    assert_eq!(build(&corners[..3], &triangles), HullError::Count);
    assert_eq!(build(&vec![corners[0]; 256], &triangles), HullError::Count);
    let mut bad = corners.clone();
    bad[3].x = f32::NAN;
    assert_eq!(build(&bad, &triangles), HullError::NotFinite);
    let mut bad = triangles.clone();
    bad[0][0] = 9;
    assert_eq!(build(&corners, &bad), HullError::Index);
    assert_eq!(build(&corners, &triangles[1..]), HullError::Open);
    // Inside out.
    let bad: Vec<[u16; 3]> = triangles.iter().map(|t| [t[0], t[2], t[1]]).collect();
    assert_eq!(build(&corners, &bad), HullError::NotConvex);
    // Dented.
    let mut bad = corners.clone();
    bad[7] = vec3(-0.5, -0.5, -0.5);
    assert_eq!(build(&bad, &triangles), HullError::NotConvex);
}

/// The vertices alone say how far apart shapes are, so merging changes no gap.
#[test]
fn a_box_and_its_hull_have_the_same_contacts() {
    let mut rng = Rng::stream(6, StreamId(0));
    let h = vec3(0.4, 0.7, 0.3);
    let (corners, triangles) = box_mesh(h);
    let hull = Hull::new(&corners, &triangles).unwrap();
    let mut pushed = 0;
    for _ in 0..500 {
        let place = |rng: &mut Rng| {
            let p = direction(rng) * between(rng, 0.0, 0.9);
            turned(p.x, p.y, p.z, direction(rng), between(rng, 0.0, TAU))
        };
        let (pa, pb) = (place(&mut rng), place(&mut rng));
        let other = boxed(0.5, 0.2, 0.6);
        let c = find(&Convex::Box { half_extents: h }, &pa, &other, &pb, 1.0).unwrap();
        let d = find(&Convex::Hull(&hull), &pa, &other, &pb, 1.0).unwrap();
        assert!((gap(&c) - gap(&d)).abs() < 2e-6, "{} {}", gap(&c), gap(&d));
        pushed += usize::from(gap(&c) < 0.0);
    }
    assert!(pushed > 100);
}
