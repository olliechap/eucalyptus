//! A triangle navmesh: containment, nearest point, and a vertex path.
//! Crowd agents and dynamic obstacles are still to do.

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

    /// Straight line when it stays on the mesh, otherwise a walk along vertices.
    /// An empty result means the points are not on a connected mesh.
    pub fn path(&self, from: Vec2, to: Vec2) -> Vec<Vec2> {
        let Some(start) = self.nearest(from) else {
            return Vec::new();
        };
        let Some(goal) = self.nearest(to) else {
            return Vec::new();
        };
        if segment_inside(self, start, goal) {
            return vec![start, goal];
        }
        let mut vertices = Vec::new();
        for tri in &self.triangles {
            for vertex in [tri.a, tri.b, tri.c] {
                if !vertices
                    .iter()
                    .any(|existing: &Vec2| same_point(*existing, vertex))
                {
                    vertices.push(vertex);
                }
            }
        }
        let Some(start_index) = nearest_index(&vertices, start) else {
            return Vec::new();
        };
        let Some(goal_index) = nearest_index(&vertices, goal) else {
            return Vec::new();
        };
        let mut neighbors = vec![Vec::new(); vertices.len()];
        for tri in &self.triangles {
            let ids = [
                index_of(&vertices, tri.a),
                index_of(&vertices, tri.b),
                index_of(&vertices, tri.c),
            ];
            for pair in [(0, 1), (1, 2), (2, 0)] {
                if let (Some(left), Some(right)) = (ids[pair.0], ids[pair.1]) {
                    if !neighbors[left].contains(&right) {
                        neighbors[left].push(right);
                        neighbors[right].push(left);
                    }
                }
            }
        }
        let mut previous = vec![None; vertices.len()];
        let mut queue = std::collections::VecDeque::from([start_index]);
        previous[start_index] = Some(start_index);
        while let Some(current) = queue.pop_front() {
            if current == goal_index {
                break;
            }
            for next in &neighbors[current] {
                if previous[*next].is_none() {
                    previous[*next] = Some(current);
                    queue.push_back(*next);
                }
            }
        }
        if previous[goal_index].is_none() {
            return Vec::new();
        }
        let mut chain = Vec::new();
        let mut cursor = goal_index;
        loop {
            chain.push(vertices[cursor]);
            if cursor == start_index {
                break;
            }
            cursor = previous[cursor].unwrap_or(start_index);
        }
        chain.reverse();
        chain
    }
}

fn segment_inside(mesh: &NavMesh, from: Vec2, to: Vec2) -> bool {
    (0..=4).all(|step| {
        let t = step as f32 / 4.0;
        mesh.contains(Vec2::new(
            from.x + (to.x - from.x) * t,
            from.y + (to.y - from.y) * t,
        ))
    })
}

fn same_point(left: Vec2, right: Vec2) -> bool {
    (left.x - right.x).abs() <= 1e-4 && (left.y - right.y).abs() <= 1e-4
}

fn index_of(vertices: &[Vec2], point: Vec2) -> Option<usize> {
    vertices
        .iter()
        .position(|vertex| same_point(*vertex, point))
}

fn nearest_index(vertices: &[Vec2], point: Vec2) -> Option<usize> {
    vertices
        .iter()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            let left = (**left - point).length();
            let right = (**right - point).length();
            left.partial_cmp(&right)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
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
        let direct = mesh.path(Vec2::new(0.2, 0.2), Vec2::new(0.4, 0.2));
        assert_eq!(direct.len(), 2);
        let mut split = mesh;
        split.triangles.push(Triangle {
            a: Vec2::new(10.0, 10.0),
            b: Vec2::new(12.0, 10.0),
            c: Vec2::new(10.0, 12.0),
        });
        assert!(split
            .path(Vec2::new(0.2, 0.2), Vec2::new(11.0, 11.0))
            .is_empty());
        let joined = NavMesh {
            triangles: vec![
                Triangle {
                    a: Vec2::new(0.0, 0.0),
                    b: Vec2::new(2.0, 0.0),
                    c: Vec2::new(0.0, 2.0),
                },
                Triangle {
                    a: Vec2::new(2.0, 0.0),
                    b: Vec2::new(2.0, 2.0),
                    c: Vec2::new(0.0, 2.0),
                },
            ],
        };
        let walked = joined.path(Vec2::new(0.1, 0.1), Vec2::new(1.9, 1.9));
        assert!(walked.len() >= 2);
    }
}
