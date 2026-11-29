//! The cooked cluster mesh (`ClusterMesh`, `MCLM`): a mesh split into clusters of triangles at
//! several levels of detail, with the error and bounds that let every cluster decide on its own
//! whether it is drawn (GEOM-06). The cluster builder (`euc_geometry_build`) writes it; the
//! runtime reads it. This crate has no cook code and no third-party mesh code.
//!
//! # The rule that picks a level of detail
//!
//! Level 0 is the source mesh in clusters. Each higher level comes from groups of adjacent
//! clusters simplified to about half their triangles and split into clusters again. A cluster
//! records the error and bounding sphere of the group it was made from (`error`,
//! `lod_bounds`) and of the group it was simplified into (`parent_error`, `parent_bounds`).
//! Both grow up the levels: a parent's error is at least each child's, and its sphere holds
//! each child's. So for any way of projecting an error to the screen that grows with the error
//! and with nearness to the sphere, a cluster is drawn when its own projected error is within
//! the threshold and its parent's is not ([`ClusterMesh::select`]). Clusters of one group share
//! their numbers, so a group is always replaced whole, and because a group is simplified with
//! its boundary locked, any such cut has no cracks.

mod codec;
pub mod fallback;
pub mod impostor;

pub use codec::{decode, encode, FORMAT_VERSION, MAGIC};
pub use fallback::FallbackMesh;

/// A malformed or oversized cluster mesh.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FormatError {
    #[error("cluster mesh: {0}")]
    Malformed(String),
}

/// A bounding sphere in the mesh's own space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sphere {
    pub center: [f32; 3],
    pub radius: f32,
}

impl Sphere {
    /// Whether `other` lies inside this sphere, with a tolerance for rounding.
    pub fn contains(&self, other: &Sphere) -> bool {
        let d = distance(self.center, other.center);
        d + other.radius <= self.radius * (1.0 + 1e-4) + 1e-5
    }

    /// The distance from `point` to the sphere's surface; 0 inside it.
    pub fn distance_to(&self, point: [f32; 3]) -> f32 {
        (distance(self.center, point) - self.radius).max(0.0)
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// One cluster: a run of triangles in [`ClusterMesh::indices`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cluster {
    /// The first index of its triangles in [`ClusterMesh::indices`].
    pub first_index: u32,
    /// Three times its triangle count.
    pub index_count: u32,
    /// The material section it belongs to.
    pub section: u16,
    /// 0 for the source mesh's clusters, rising with each simplification.
    pub level: u16,
    /// A sphere around its own triangles, for culling.
    pub bounds: Sphere,
    /// The axis of its triangles' normals and the cosine past which it faces away (1 or more
    /// when the cone is too wide to cull by).
    pub cone_axis: [f32; 3],
    pub cone_cutoff: f32,
    /// The error of the simplification that made it, in the mesh's units; 0 at level 0.
    pub error: f32,
    /// The sphere its error is measured from: its own at level 0, else its group's.
    pub lod_bounds: Sphere,
    /// The error of the group it was simplified into; infinite for a cluster with no coarser
    /// form.
    pub parent_error: f32,
    /// That group's sphere.
    pub parent_bounds: Sphere,
}

impl Cluster {
    pub fn triangle_count(&self) -> u32 {
        self.index_count / 3
    }

    /// Whether nothing coarser replaces it.
    pub fn is_root(&self) -> bool {
        self.parent_error == f32::INFINITY
    }
}

/// How a level of detail is picked: the error allowed at a point of view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cut {
    /// Every cluster whose error is within this many of the mesh's units, wherever it is.
    Error(f32),
    /// From `eye` (in the mesh's space), an error may be `error_per_distance` times the
    /// distance to its sphere: the tangent of the angle one pixel of error covers, times the
    /// pixels allowed.
    View {
        eye: [f32; 3],
        error_per_distance: f32,
    },
}

impl Cut {
    /// Whether an error measured from `bounds` is within this cut's threshold.
    pub fn accepts(&self, error: f32, bounds: &Sphere) -> bool {
        match *self {
            Cut::Error(threshold) => error <= threshold,
            Cut::View {
                eye,
                error_per_distance,
            } => {
                // An infinite error never passes, even from infinitely far.
                error.is_finite() && error <= error_per_distance * bounds.distance_to(eye)
            }
        }
    }
}

/// A cooked mesh as clusters at every level of detail.
///
/// Version 1 keeps one vertex buffer and 32-bit indices for every cluster. Streaming pages,
/// quantised vertices, 8-bit local indices and the hierarchy over groups are GEOM-07's and
/// GEOM-08's, and will change the stored form, not this rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClusterMesh {
    pub positions: Vec<[f32; 3]>,
    /// Empty, or one a vertex.
    pub normals: Vec<[f32; 3]>,
    /// Empty, or one a vertex.
    pub uv0: Vec<[f32; 2]>,
    /// Every cluster's triangles, as indices into the vertex arrays.
    pub indices: Vec<u32>,
    /// Level 0 first, then each level in the order it was built.
    pub clusters: Vec<Cluster>,
    /// Material sections of the source mesh.
    pub section_count: u16,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

impl ClusterMesh {
    /// The triangles of cluster `index`, as vertex indices.
    pub fn triangles(&self, index: usize) -> &[u32] {
        self.clusters
            .get(index)
            .and_then(|c| {
                let start = c.first_index as usize;
                self.indices.get(start..start + c.index_count as usize)
            })
            .unwrap_or(&[])
    }

    /// Levels of detail, counting level 0.
    pub fn level_count(&self) -> u16 {
        self.clusters.iter().map(|c| c.level + 1).max().unwrap_or(0)
    }

    /// Triangles in the source mesh (level 0); `u32::MAX` when that does not fit, which only
    /// clusters sharing their indices can make.
    pub fn source_triangles(&self) -> u32 {
        self.clusters
            .iter()
            .filter(|c| c.level == 0)
            .map(Cluster::triangle_count)
            .fold(0u32, u32::saturating_add)
    }

    /// Whether cluster `index` is drawn for `cut`: its own error is within the threshold and
    /// the error of what would replace it is not.
    pub fn selected(&self, index: usize, cut: &Cut) -> bool {
        self.clusters.get(index).is_some_and(|c| {
            cut.accepts(c.error, &c.lod_bounds) && !cut.accepts(c.parent_error, &c.parent_bounds)
        })
    }

    /// The clusters drawn for `cut`, in order. Each is tested on its own: this is the CPU
    /// reference of what a GPU cull does in parallel.
    pub fn select(&self, cut: &Cut) -> Vec<u32> {
        (0..self.clusters.len())
            .filter(|i| self.selected(*i, cut))
            .map(|i| i as u32)
            .collect()
    }

    /// The triangle list of a cut: the triangles of every selected cluster.
    pub fn cut_indices(&self, cut: &Cut) -> Vec<u32> {
        self.select(cut)
            .into_iter()
            .flat_map(|i| self.triangles(i as usize).iter().copied())
            .collect()
    }

    /// The coarsest whole mesh: every cluster nothing replaces. It stands in for the spec's
    /// fallback mesh until that has its own budget.
    pub fn coarsest_indices(&self) -> Vec<u32> {
        self.cut_indices(&Cut::Error(f32::MAX))
    }

    /// Checks everything a reader relies on: array lengths, index ranges, finite numbers, and
    /// that errors and bounds grow from each cluster to its parent group.
    pub fn validate(&self) -> Result<(), FormatError> {
        let bad = |what: String| Err(FormatError::Malformed(what));
        let vertices = self.positions.len();
        if !self.normals.is_empty() && self.normals.len() != vertices {
            return bad(format!(
                "{} normals for {vertices} vertices",
                self.normals.len()
            ));
        }
        if !self.uv0.is_empty() && self.uv0.len() != vertices {
            return bad(format!("{} uvs for {vertices} vertices", self.uv0.len()));
        }
        if let Some(i) = self.indices.iter().find(|i| **i as usize >= vertices) {
            return bad(format!("index {i} past {vertices} vertices"));
        }
        let finite3 = |v: &[f32; 3]| v.iter().all(|x| x.is_finite());
        if !self.positions.iter().all(finite3)
            || !self.normals.iter().all(finite3)
            || !self.uv0.iter().all(|v| v.iter().all(|x| x.is_finite()))
            || !finite3(&self.bounds_min)
            || !finite3(&self.bounds_max)
        {
            return bad("a vertex or bound is not finite".into());
        }
        for (n, c) in self.clusters.iter().enumerate() {
            let end = u64::from(c.first_index) + u64::from(c.index_count);
            if c.index_count == 0
                || !c.index_count.is_multiple_of(3)
                || end > self.indices.len() as u64
            {
                return bad(format!("cluster {n} has a bad index range"));
            }
            if c.section >= self.section_count {
                return bad(format!("cluster {n} names section {}", c.section));
            }
            if c.level == u16::MAX {
                return bad(format!(
                    "cluster {n} is at level {}, past the last",
                    c.level
                ));
            }
            let sphere = |s: &Sphere| finite3(&s.center) && s.radius.is_finite() && s.radius >= 0.0;
            if !sphere(&c.bounds)
                || !sphere(&c.lod_bounds)
                || !sphere(&c.parent_bounds)
                || !finite3(&c.cone_axis)
                || !c.cone_cutoff.is_finite()
            {
                return bad(format!("cluster {n} has a bound that is not finite"));
            }
            if !(c.error.is_finite() && c.error >= 0.0) || c.parent_error.is_nan() {
                return bad(format!("cluster {n} has a bad error"));
            }
            if c.parent_error < c.error {
                return bad(format!("cluster {n}'s parent error is under its own"));
            }
            if !c.is_root() && !c.parent_bounds.contains(&c.lod_bounds) {
                return bad(format!("cluster {n}'s parent bounds do not hold its own"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sphere(x: f32, radius: f32) -> Sphere {
        Sphere {
            center: [x, 0.0, 0.0],
            radius,
        }
    }

    /// Two level-0 clusters and the one cluster their group was simplified into.
    pub(crate) fn small() -> ClusterMesh {
        let group = sphere(0.5, 2.0);
        let leaf = |first_index: u32, x: f32| Cluster {
            first_index,
            index_count: 3,
            section: 0,
            level: 0,
            bounds: sphere(x, 1.0),
            cone_axis: [0.0, 0.0, 1.0],
            cone_cutoff: 0.5,
            error: 0.0,
            lod_bounds: sphere(x, 1.0),
            parent_error: 0.25,
            parent_bounds: group,
        };
        ClusterMesh {
            positions: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uv0: Vec::new(),
            indices: vec![0, 1, 2, 2, 1, 3, 0, 1, 3],
            clusters: vec![
                leaf(0, 0.0),
                leaf(3, 1.0),
                Cluster {
                    first_index: 6,
                    index_count: 3,
                    section: 0,
                    level: 1,
                    bounds: sphere(0.5, 1.5),
                    cone_axis: [0.0, 0.0, 1.0],
                    cone_cutoff: 0.5,
                    error: 0.25,
                    lod_bounds: group,
                    parent_error: f32::INFINITY,
                    parent_bounds: group,
                },
            ],
            section_count: 1,
            bounds_min: [0.0, 0.0, 0.0],
            bounds_max: [1.0, 1.0, 0.0],
        }
    }

    #[test]
    fn a_cut_draws_a_group_or_what_replaces_it_never_both() {
        let mesh = small();
        assert_eq!(mesh.validate(), Ok(()));
        assert_eq!((mesh.level_count(), mesh.source_triangles()), (2, 2));
        // No error allowed: the source clusters. Enough allowed: the simplified one.
        assert_eq!(mesh.select(&Cut::Error(0.0)), vec![0, 1]);
        assert_eq!(mesh.select(&Cut::Error(0.2)), vec![0, 1]);
        assert_eq!(mesh.select(&Cut::Error(0.25)), vec![2]);
        assert_eq!(mesh.coarsest_indices(), vec![0, 1, 3]);
        assert_eq!(mesh.cut_indices(&Cut::Error(0.0)), vec![0, 1, 2, 2, 1, 3]);
        // From a point of view the allowed error grows with distance: near, the source; far,
        // the simplified cluster. The group's sphere reaches 2 from (0.5, 0, 0).
        let from = |x: f32| Cut::View {
            eye: [x, 0.0, 0.0],
            error_per_distance: 0.05,
        };
        assert_eq!(
            mesh.select(&from(5.0)),
            vec![0, 1],
            "2.5 away: 0.125 allowed"
        );
        assert_eq!(mesh.select(&from(8.0)), vec![2], "5.5 away: 0.275 allowed");
        // Inside the group's sphere nothing but the source is good enough.
        assert_eq!(mesh.select(&from(0.5)), vec![0, 1]);
        // A root is never replaced, however far.
        assert_eq!(mesh.select(&from(1.0e9)), vec![2]);
    }

    #[test]
    fn validate_names_what_is_wrong() {
        let check = |change: fn(&mut ClusterMesh), what: &str| {
            let mut mesh = small();
            change(&mut mesh);
            let err = mesh.validate().unwrap_err().to_string();
            assert!(err.contains(what), "{err}");
        };
        check(|m| m.indices[4] = 9, "index 9");
        check(|m| m.normals.pop().map(|_| ()).unwrap(), "normals");
        check(|m| m.uv0 = vec![[0.0; 2]; 3], "uvs");
        check(|m| m.positions[0][1] = f32::NAN, "not finite");
        check(|m| m.clusters[1].index_count = 4, "index range");
        check(|m| m.clusters[2].first_index = 7, "index range");
        check(|m| m.clusters[0].section = 1, "section");
        check(|m| m.clusters[0].parent_error = -1.0, "parent error");
        check(|m| m.clusters[2].error = f32::INFINITY, "bad error");
        check(|m| m.clusters[0].bounds.radius = f32::NAN, "not finite");
        // A parent sphere that does not hold the child's breaks the rule that picks a level.
        check(
            |m| m.clusters[0].parent_bounds = sphere(0.5, 1.0),
            "parent bounds",
        );
    }
}
