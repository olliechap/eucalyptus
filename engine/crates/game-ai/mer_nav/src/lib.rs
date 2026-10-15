//! A triangle navmesh query. Crowd agents and dynamic obstacles are still to do.

#![forbid(unsafe_code)]

use mer_math::Vec2;

#[derive(Clone, Copy, Debug)]
pub struct Triangle {
    pub a: Vec2,
    pub b: Vec2,
    pub c: Vec2,
}

#[derive(Clone, Debug, Default)]
pub struct NavMesh {
    pub triangles: Vec<Triangle>,
}

impl NavMesh {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contains(&self, point: Vec2) -> bool {
        self.triangles
            .iter()
            .any(|tri| point_in_triangle(point, *tri))
    }

    pub fn nearest(&self, point: Vec2) -> Option<Vec2> {
        if self.contains(point) {
            return Some(point);
        }
        let mut best: Option<(f32, Vec2)> = None;
        for tri in &self.triangles {
            for vertex in [tri.a, tri.b, tri.c] {
                let dist = (vertex - point).length();
                if best.is_none_or(|(best_dist, _)| dist < best_dist) {
                    best = Some((dist, vertex));
                }
            }
        }
        best.map(|(_, vertex)| vertex)
    }
}

fn point_in_triangle(p: Vec2, tri: Triangle) -> bool {
    let side = |a: Vec2, b: Vec2| (p.x - b.x) * (a.y - b.y) - (a.x - b.x) * (p.y - b.y);
    let ab = side(tri.a, tri.b);
    let bc = side(tri.b, tri.c);
    let ca = side(tri.c, tri.a);
    (ab >= 0.0 && bc >= 0.0 && ca >= 0.0) || (ab <= 0.0 && bc <= 0.0 && ca <= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_hits_the_triangle_and_snaps_outside() {
        let mesh = NavMesh {
            triangles: vec![Triangle {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(2.0, 0.0),
                c: Vec2::new(0.0, 2.0),
            }],
        };
        assert!(mesh.contains(Vec2::new(0.2, 0.2)));
        assert!(!mesh.contains(Vec2::new(3.0, 3.0)));
        assert_eq!(mesh.nearest(Vec2::new(3.0, 3.0)), Some(Vec2::new(2.0, 0.0)));
    }
}
