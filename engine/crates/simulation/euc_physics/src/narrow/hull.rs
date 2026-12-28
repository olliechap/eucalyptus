//! A convex hull with its triangles merged into faces, made once when a shape is loaded.

use euc_math::Vec3;

use super::vec::V;

/// As many as a cooked hull may have.
pub(crate) const MAX_VERTICES: usize = euc_physics_format::MAX_HULL_VERTICES;

/// Why a hull was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HullError {
    /// Fewer than four vertices or triangles, or more vertices than [`MAX_VERTICES`].
    Count,
    /// A coordinate is not finite.
    NotFinite,
    /// A triangle names a missing vertex, or one twice.
    Index,
    /// An edge does not join two triangles running opposite ways.
    Open,
    /// A vertex is outside a triangle's plane, or the hull has no volume.
    NotConvex,
}

/// One flat face: a run of [`Hull::loops`], counter-clockwise seen from outside.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Face {
    pub normal: V,
    pub first: u32,
    pub count: u32,
}

/// Vertices as given, and flat faces. Distances and depths come from the vertices alone; faces only
/// say where contact points go.
#[derive(Clone, Debug)]
pub(crate) struct Hull {
    pub vertices: Vec<Vec3>,
    pub faces: Vec<Face>,
    /// `(vertex, edge)` pairs: the edge runs from this vertex to the next one of its face, and has
    /// the same id seen from the face on its other side.
    pub loops: Vec<(u16, u16)>,
    /// By edge id: its two vertices, and the two faces it is between.
    pub edges: Vec<[u16; 4]>,
    pub centre: V,
    /// The farthest vertex from the origin.
    pub reach: f64,
}

/// How far, per metre of the hull's size, a vertex may lie off a face's plane and still be on the
/// face: a few times the `f32` rounding of a cooked vertex.
const COPLANAR: f64 = 4e-6;
/// How far outside a plane, per metre, a vertex may be before the hull is not convex. The cooked
/// loader's own bar.
const CONVEX: f64 = 1e-4;

impl Hull {
    /// About how many bytes it holds.
    pub fn memory_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.vertices)
            + size_of_val(&*self.faces)
            + size_of_val(&*self.loops)
            + size_of_val(&*self.edges)
    }

    /// From a closed convex surface of outward, counter-clockwise triangles, as `.mphys` stores one.
    pub fn new(vertices: &[Vec3], triangles: &[[u16; 3]]) -> Result<Hull, HullError> {
        let n = vertices.len();
        if !(4..=MAX_VERTICES).contains(&n) || triangles.len() < 4 {
            return Err(HullError::Count);
        }
        let p: Vec<V> = vertices.iter().map(|q| V::of(*q)).collect();
        if p.iter().any(|q| !q.is_finite()) {
            return Err(HullError::NotFinite);
        }
        let across = neighbours(triangles, n)?;
        let centre = p.iter().fold(V::ZERO, |s, q| s + *q) * (1.0 / n as f64);
        let extent = p.iter().map(|q| (*q - centre).len()).fold(0.0, f64::max);
        let planes = check_planes(&p, triangles, extent)?;

        // Merge from the largest triangle down, so a sliver never sets a face's plane.
        let mut order: Vec<usize> = (0..triangles.len()).collect();
        order.sort_by(|a, b| planes[*b].1.total_cmp(&planes[*a].1).then(a.cmp(b)));
        let mut face_of = vec![usize::MAX; triangles.len()];
        let mut seeds = Vec::new();
        for seed in order {
            if face_of[seed] != usize::MAX {
                continue;
            }
            let id = seeds.len();
            seeds.push(seed);
            face_of[seed] = id;
            let normal = planes[seed].0;
            let on = p[usize::from(triangles[seed][0])];
            let mut open = vec![seed];
            while let Some(t) = open.pop() {
                for next in across[t] {
                    let flat = triangles[next]
                        .iter()
                        .all(|i| (p[usize::from(*i)] - on).dot(normal).abs() <= COPLANAR * extent);
                    // A sliver's own normal is noise.
                    let sliver = planes[next].1 <= COPLANAR * extent * extent;
                    let same_side = sliver || planes[next].0.dot(normal) > 0.0;
                    if face_of[next] == usize::MAX && flat && same_side {
                        face_of[next] = id;
                        open.push(next);
                    }
                }
            }
        }

        let mut hull = Hull {
            vertices: vertices.to_vec(),
            faces: Vec::new(),
            loops: Vec::new(),
            edges: Vec::new(),
            centre,
            reach: p.iter().map(|q| q.len()).fold(0.0, f64::max),
        };
        for (id, seed) in seeds.iter().enumerate() {
            let members: Vec<usize> = (0..triangles.len()).filter(|t| face_of[*t] == id).collect();
            match outline(triangles, &across, &face_of, &members) {
                Some(ring) => hull.push_face(&p, &ring, planes[*seed].0),
                // Merged into something with a hole or a pinch: keep the triangles apart.
                None => {
                    for t in members {
                        hull.push_face(&p, &triangles[t], planes[t].0);
                    }
                }
            }
        }
        hull.name_edges();
        Ok(hull)
    }

    fn push_face(&mut self, p: &[V], ring: &[u16], fallback: V) {
        // Newell's normal: the average over the whole outline.
        let origin = p[usize::from(ring[0])];
        let mut sum = V::ZERO;
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            sum = sum + (p[usize::from(*a)] - origin).cross(p[usize::from(b)] - origin);
        }
        self.faces.push(Face {
            normal: sum.unit().unwrap_or(fallback),
            first: self.loops.len() as u32,
            count: ring.len() as u32,
        });
        self.loops.extend(ring.iter().map(|i| (*i, 0)));
    }

    fn name_edges(&mut self) {
        let mut ids = std::collections::BTreeMap::<(u16, u16), u16>::new();
        for (f, face) in self.faces.iter().enumerate() {
            let (first, count) = (face.first as usize, face.count as usize);
            for i in 0..count {
                let a = self.loops[first + i].0;
                let b = self.loops[first + (i + 1) % count].0;
                let next = ids.len() as u16;
                let id = *ids.entry((a.min(b), a.max(b))).or_insert(next);
                self.loops[first + i].1 = id;
                let f = f as u16;
                match self.edges.get_mut(usize::from(id)) {
                    Some(edge) => edge[3] = f,
                    None => self.edges.push([a, b, f, f]),
                }
            }
        }
    }

    pub fn ring(&self, face: usize) -> &[(u16, u16)] {
        let f = &self.faces[face];
        &self.loops[f.first as usize..(f.first + f.count) as usize]
    }
}

/// The triangle across each edge of each triangle.
fn neighbours(triangles: &[[u16; 3]], n: usize) -> Result<Vec<[usize; 3]>, HullError> {
    let mut edges = std::collections::BTreeMap::<(u16, u16), usize>::new();
    for (t, tri) in triangles.iter().enumerate() {
        for i in 0..3 {
            let (a, b) = (tri[i], tri[(i + 1) % 3]);
            if usize::from(a) >= n || a == b {
                return Err(HullError::Index);
            }
            if edges.insert((a, b), t).is_some() {
                return Err(HullError::Open);
            }
        }
    }
    let across = |a: u16, b: u16| edges.get(&(b, a)).copied().ok_or(HullError::Open);
    triangles
        .iter()
        .map(|t| {
            Ok([
                across(t[0], t[1])?,
                across(t[1], t[2])?,
                across(t[2], t[0])?,
            ])
        })
        .collect()
}

/// Each triangle's unit normal and twice its area, once every vertex is on or behind each.
fn check_planes(p: &[V], triangles: &[[u16; 3]], extent: f64) -> Result<Vec<(V, f64)>, HullError> {
    let mut volume = 0.0;
    let mut planes = Vec::with_capacity(triangles.len());
    for t in triangles {
        let [a, b, c] = t.map(|i| p[usize::from(i)]);
        let cross = (b - a).cross(c - a);
        let Some(normal) = cross.unit() else {
            planes.push((V::Y, 0.0));
            continue;
        };
        if p.iter().any(|q| (*q - a).dot(normal) > CONVEX * extent) {
            return Err(HullError::NotConvex);
        }
        volume += (a - p[0]).dot(cross);
        planes.push((normal, cross.len()));
    }
    if volume <= 0.0 {
        return Err(HullError::NotConvex);
    }
    Ok(planes)
}

/// The single loop round a set of triangles, or `None` when their border is not one simple loop.
fn outline(
    triangles: &[[u16; 3]],
    across: &[[usize; 3]],
    face_of: &[usize],
    members: &[usize],
) -> Option<Vec<u16>> {
    let mut next = std::collections::BTreeMap::<u16, u16>::new();
    for t in members {
        for i in 0..3 {
            if face_of[across[*t][i]] != face_of[*t]
                && next
                    .insert(triangles[*t][i], triangles[*t][(i + 1) % 3])
                    .is_some()
            {
                return None;
            }
        }
    }
    let start = *next.keys().next()?;
    let mut ring = vec![start];
    let mut at = next[&start];
    while at != start {
        ring.push(at);
        if ring.len() > next.len() {
            return None;
        }
        at = *next.get(&at)?;
    }
    (ring.len() == next.len() && ring.len() >= 3).then_some(ring)
}
