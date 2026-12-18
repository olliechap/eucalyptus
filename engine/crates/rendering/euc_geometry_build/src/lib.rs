//! The cluster builder (GEOM-06): a triangle mesh in, a [`ClusterMesh`] out.
//!
//! The method is the cluster-group hierarchy described for Nanite (Karis et al., 2021), built
//! on meshoptimizer's meshlet builder, cluster partitioner and simplifier:
//!
//! 1. Split the mesh into clusters of at most 128 triangles (level 0).
//! 2. Partition the clusters into groups of adjacent clusters.
//! 3. Lock every vertex on a boundary between groups, simplify each group to half its
//!    triangles, and split the result into clusters again: the next level.
//! 4. Give each new cluster its group's error (the simplification's plus the largest of its
//!    children's) and a sphere that holds its children's spheres, and give the children the
//!    same two numbers as their parent's. Repeat from 2 until one cluster is left or nothing
//!    simplifies.
//!
//! Because a group's boundary does not move when it is simplified, a group and its simplified
//! form fit the same hole, and any mix of the two across groups has no cracks. Because the
//! grouping is redone at every level, a boundary locked at one level is inside a group at the
//! next and can go. The build is single-threaded and deterministic: the same mesh and settings
//! give the same bytes.

use std::collections::BTreeMap;

pub mod charts;
pub mod fallback;
pub mod impostor;
pub mod sample;

pub use euc_geometry_format::{Cluster, ClusterMesh, Cut, FallbackMesh, FormatError, Sphere};
pub use fallback::{build_fallback, FallbackStats};

/// The version of the builder's output. Bump it whenever the same input gives other bytes, so
/// caches keyed on it miss.
pub const CLUSTER_BUILDER_VERSION: u32 = 1;

/// A mesh to build from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceMesh {
    pub positions: Vec<[f32; 3]>,
    /// Empty, or one a vertex.
    pub normals: Vec<[f32; 3]>,
    /// Empty, or one a vertex.
    pub uv0: Vec<[f32; 2]>,
    /// A triangle list.
    pub indices: Vec<u32>,
    /// Material sections as index ranges; empty for one section over every index. Sections
    /// are built apart and the vertices they share never move.
    pub sections: Vec<Section>,
}

/// One material's triangles: a range of [`SourceMesh::indices`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Section {
    pub first_index: u32,
    pub index_count: u32,
}

/// How the hierarchy is built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClusterBuildSettings {
    /// Most triangles in a cluster; a multiple of 4, at most 512.
    pub max_triangles: u32,
    /// Most vertices in a cluster; at most 256.
    pub max_vertices: u32,
    /// Clusters a group aims for. Groups of 8 halve to about 4 parents each.
    pub group_size: u32,
    /// The share of a group's triangles its simplified form aims for.
    pub simplify_ratio: f32,
    /// A group that keeps more than this share of its triangles did not simplify: its clusters
    /// stay as they are, with nothing coarser, and their vertices are locked for good.
    pub stuck_ratio: f32,
    /// How much a normal's change counts against a move in position, in the mesh's units per
    /// unit of normal. 0 ignores normals.
    pub normal_weight: f32,
    /// As [`Self::normal_weight`], for texture coordinates.
    pub uv_weight: f32,
    /// Levels past level 0; `None` builds until one cluster is left.
    pub max_levels: Option<u16>,
}

impl Default for ClusterBuildSettings {
    fn default() -> Self {
        Self {
            max_triangles: 128,
            max_vertices: 128,
            group_size: 8,
            simplify_ratio: 0.5,
            stuck_ratio: 0.85,
            normal_weight: 0.5,
            uv_weight: 0.25,
            max_levels: None,
        }
    }
}

/// A mesh or settings the builder cannot use.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GeometryBuildError {
    #[error("cluster build: {0}")]
    Input(String),
    #[error("cluster build: {0}")]
    Settings(String),
}

/// What a build did, for cook reports.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildStats {
    pub source_triangles: u32,
    pub clusters: u32,
    pub levels: u16,
    /// Triangles in the coarsest whole mesh.
    pub coarsest_triangles: u32,
    /// Clusters with nothing coarser: the roots.
    pub roots: u32,
    /// Level-0 to last-level groups that would not simplify.
    pub stuck_groups: u32,
    /// The largest error of any cluster, in the mesh's units.
    pub max_error: f32,
}

struct Work<'a> {
    settings: &'a ClusterBuildSettings,
    /// Positions as bytes, for meshoptimizer's adapter.
    position_bytes: &'a [u8],
    positions: &'a [[f32; 3]],
    /// Normals then uvs, flattened a vertex, and their weights; empty with no attributes.
    attributes: &'a [f32],
    attribute_weights: &'a [f32],
    /// Vertex to the first vertex at the same position.
    remap: &'a [u32],
}

/// A cluster as the meshlet builder made it: its triangles, culling sphere and normal cone.
struct Built {
    indices: Vec<u32>,
    bounds: Sphere,
    cone_axis: [f32; 3],
    cone_cutoff: f32,
}

/// One cluster while the hierarchy is built.
struct Pending {
    indices: Vec<u32>,
    lod_bounds: Sphere,
    error: f32,
    /// Its place in the output.
    out: usize,
}

fn sphere_of_points(points: impl Iterator<Item = [f32; 3]> + Clone) -> Sphere {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in points.clone() {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let center = [0, 1, 2].map(|i| 0.5 * (lo[i] + hi[i]));
    let radius = points.map(|p| distance(center, p)).fold(0.0f32, f32::max);
    Sphere { center, radius }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// A sphere that holds every sphere of `spheres`: centred on the mean of their centres.
fn sphere_of_spheres(spheres: &[Sphere]) -> Sphere {
    let n = spheres.len().max(1) as f32;
    let mut center = [0.0f32; 3];
    for s in spheres {
        for (sum, c) in center.iter_mut().zip(s.center) {
            *sum += c / n;
        }
    }
    let radius = spheres
        .iter()
        .map(|s| distance(center, s.center) + s.radius)
        .fold(0.0f32, f32::max);
    // A hair over, so rounding never leaves a child outside.
    Sphere {
        center,
        radius: radius * (1.0 + 1e-5),
    }
}

impl Work<'_> {
    fn adapter(&self) -> Result<meshopt::VertexDataAdapter<'_>, GeometryBuildError> {
        meshopt::VertexDataAdapter::new(self.position_bytes, 12, 0)
            .map_err(|e| GeometryBuildError::Input(e.to_string()))
    }

    /// Splits a triangle list into clusters, each with its culling sphere and normal cone.
    fn clusterize(&self, indices: &[u32]) -> Result<Vec<Built>, GeometryBuildError> {
        let adapter = self.adapter()?;
        let built = meshopt::build_meshlets(
            indices,
            &adapter,
            self.settings.max_vertices as usize,
            self.settings.max_triangles as usize,
            0.0,
        );
        let mut out = Vec::with_capacity(built.len());
        for (k, raw) in built.meshlets.iter().enumerate() {
            let meshlet = built.get(k);
            let triangles = &meshlet.triangles[..raw.triangle_count as usize * 3];
            let list: Vec<u32> = triangles
                .iter()
                .map(|local| meshlet.vertices[*local as usize])
                .collect();
            if list.is_empty() {
                continue;
            }
            let bounds = meshopt::compute_meshlet_bounds(meshlet, &adapter);
            // The culling sphere is recomputed here so it is known to hold every vertex.
            let sphere = sphere_of_points(list.iter().map(|i| self.positions[*i as usize]));
            out.push(Built {
                indices: list,
                bounds: sphere,
                cone_axis: bounds.cone_axis,
                cone_cutoff: bounds.cone_cutoff,
            });
        }
        Ok(out)
    }

    /// Groups clusters by the vertices they share. Returns each group's clusters, in order.
    fn partition(&self, clusters: &[&Pending]) -> Vec<Vec<usize>> {
        let target = self.settings.group_size as usize;
        if clusters.len() <= target {
            return vec![(0..clusters.len()).collect()];
        }
        // Positions decide adjacency, so a seam in the attributes does not split a group.
        let mut indices = Vec::new();
        let mut counts = Vec::with_capacity(clusters.len());
        for cluster in clusters {
            counts.push(cluster.indices.len() as u32);
            indices.extend(cluster.indices.iter().map(|i| self.remap[*i as usize]));
        }
        let mut group_of = vec![0u32; clusters.len()];
        let groups = meshopt::partition_clusters(
            &mut group_of,
            &indices,
            &counts,
            self.positions.len(),
            target,
        );
        let mut out = vec![Vec::new(); groups];
        for (cluster, group) in group_of.iter().enumerate() {
            if let Some(list) = out.get_mut(*group as usize) {
                list.push(cluster);
            }
        }
        out.retain(|g| !g.is_empty());
        out
    }

    /// Simplifies a group's triangles toward `target` indices with `locked` vertices held.
    /// Returns the new triangle list and the error in the mesh's units.
    fn simplify(
        &self,
        indices: &[u32],
        locked: &[bool],
        target: usize,
    ) -> Result<(Vec<u32>, f32), GeometryBuildError> {
        let adapter = self.adapter()?;
        let options = meshopt::SimplifyOptions::Sparse | meshopt::SimplifyOptions::ErrorAbsolute;
        let mut error = 0.0f32;
        let result = if self.attribute_weights.is_empty() {
            meshopt::simplify_with_locks(
                indices,
                &adapter,
                locked,
                target,
                f32::MAX,
                options,
                Some(&mut error),
            )
        } else {
            meshopt::simplify_with_attributes_and_locks(
                indices,
                &adapter,
                self.attributes,
                self.attribute_weights,
                self.attribute_weights.len() * 4,
                locked,
                target,
                f32::MAX,
                options,
                Some(&mut error),
            )
        };
        Ok((result, error.max(0.0)))
    }
}

fn check(mesh: &SourceMesh, settings: &ClusterBuildSettings) -> Result<(), GeometryBuildError> {
    let input = |what: String| Err(GeometryBuildError::Input(what));
    let vertices = mesh.positions.len();
    if vertices == 0 || mesh.indices.is_empty() {
        return input("the mesh has no triangles".into());
    }
    if vertices > u32::MAX as usize || mesh.indices.len() > u32::MAX as usize {
        return input("the mesh is past 32-bit indices".into());
    }
    if !mesh.indices.len().is_multiple_of(3) {
        return input(format!(
            "{} indices is not a triangle list",
            mesh.indices.len()
        ));
    }
    if let Some(i) = mesh.indices.iter().find(|i| **i as usize >= vertices) {
        return input(format!("index {i} past {vertices} vertices"));
    }
    if !mesh.normals.is_empty() && mesh.normals.len() != vertices {
        return input(format!(
            "{} normals for {vertices} vertices",
            mesh.normals.len()
        ));
    }
    if !mesh.uv0.is_empty() && mesh.uv0.len() != vertices {
        return input(format!("{} uvs for {vertices} vertices", mesh.uv0.len()));
    }
    let finite = mesh.positions.iter().flatten().all(|v| v.is_finite())
        && mesh.normals.iter().flatten().all(|v| v.is_finite())
        && mesh.uv0.iter().flatten().all(|v| v.is_finite());
    if !finite {
        return input("a vertex is not finite".into());
    }
    if mesh.sections.len() > u16::MAX as usize {
        return input("more than 65535 sections".into());
    }
    let mut next = 0u64;
    for (n, section) in mesh.sections.iter().enumerate() {
        let end = u64::from(section.first_index) + u64::from(section.index_count);
        if u64::from(section.first_index) != next
            || !section.index_count.is_multiple_of(3)
            || end > mesh.indices.len() as u64
        {
            return input(format!(
                "section {n} is not a whole run of triangles after the one before"
            ));
        }
        next = end;
    }
    if !mesh.sections.is_empty() && next != mesh.indices.len() as u64 {
        return input("the sections do not cover every index".into());
    }
    let bad = |what: &str| Err(GeometryBuildError::Settings(what.into()));
    if settings.max_triangles == 0
        || !settings.max_triangles.is_multiple_of(4)
        || settings.max_triangles > 512
    {
        return bad("max_triangles must be a multiple of 4 from 4 to 512");
    }
    if settings.max_vertices < 3 || settings.max_vertices > 256 {
        return bad("max_vertices must be from 3 to 256");
    }
    if settings.group_size < 2 {
        return bad("group_size must be at least 2");
    }
    if !(settings.simplify_ratio > 0.0 && settings.simplify_ratio < 1.0) {
        return bad("simplify_ratio must be between 0 and 1");
    }
    if !(settings.stuck_ratio > settings.simplify_ratio && settings.stuck_ratio <= 1.0) {
        return bad("stuck_ratio must be over simplify_ratio and at most 1");
    }
    if !(settings.normal_weight >= 0.0 && settings.uv_weight >= 0.0) {
        return bad("attribute weights must not be negative");
    }
    Ok(())
}

/// What one group of a level came to: its simplified clusters and the simplification's error,
/// or `None` when it would not simplify. Opaque: a [`GroupMap`] only passes it back.
pub struct GroupOutput(Result<Option<(Vec<Built>, f32)>, GeometryBuildError>);

/// Runs the groups of one level, which do not depend on each other, possibly on many threads.
/// `map` must return `f(0)` to `f(count - 1)` in that order, so the output does not depend on
/// how the work was spread.
pub trait GroupMap {
    fn map(&self, count: usize, f: &(dyn Fn(usize) -> GroupOutput + Sync)) -> Vec<GroupOutput>;
}

/// Runs every group on the calling thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Serial;

impl GroupMap for Serial {
    fn map(&self, count: usize, f: &(dyn Fn(usize) -> GroupOutput + Sync)) -> Vec<GroupOutput> {
        (0..count).map(f).collect()
    }
}

/// Builds the cluster hierarchy of `mesh` on the calling thread.
pub fn build_cluster_mesh(
    mesh: &SourceMesh,
    settings: &ClusterBuildSettings,
) -> Result<(ClusterMesh, BuildStats), GeometryBuildError> {
    build_cluster_mesh_with(mesh, settings, &Serial)
}

/// Builds the cluster hierarchy of `mesh`, simplifying the groups of each level through `map`.
/// The bytes are the same for any `map` that keeps the order.
pub fn build_cluster_mesh_with(
    mesh: &SourceMesh,
    settings: &ClusterBuildSettings,
    map: &dyn GroupMap,
) -> Result<(ClusterMesh, BuildStats), GeometryBuildError> {
    check(mesh, settings)?;
    let position_bytes: Vec<u8> = mesh
        .positions
        .iter()
        .flat_map(|p| p.iter().flat_map(|c| c.to_le_bytes()))
        .collect();
    // Normals and uvs steer the simplifier when they are there and weighted.
    let use_normals = !mesh.normals.is_empty() && settings.normal_weight > 0.0;
    let use_uvs = !mesh.uv0.is_empty() && settings.uv_weight > 0.0;
    let mut attribute_weights = Vec::new();
    if use_normals {
        attribute_weights.extend([settings.normal_weight; 3]);
    }
    if use_uvs {
        attribute_weights.extend([settings.uv_weight; 2]);
    }
    let mut attributes = Vec::with_capacity(mesh.positions.len() * attribute_weights.len());
    if !attribute_weights.is_empty() {
        for v in 0..mesh.positions.len() {
            if use_normals {
                attributes.extend(mesh.normals[v]);
            }
            if use_uvs {
                attributes.extend(mesh.uv0[v]);
            }
        }
    }
    let remap = {
        let adapter = meshopt::VertexDataAdapter::new(&position_bytes, 12, 0)
            .map_err(|e| GeometryBuildError::Input(e.to_string()))?;
        meshopt::generate_position_remap(&adapter)
    };
    let work = Work {
        settings,
        position_bytes: &position_bytes,
        positions: &mesh.positions,
        attributes: &attributes,
        attribute_weights: &attribute_weights,
        remap: &remap,
    };

    let whole = [Section {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
    }];
    let sections = if mesh.sections.is_empty() {
        &whole[..]
    } else {
        &mesh.sections[..]
    };
    // A position used by two sections is a border between materials: it never moves, or the
    // sections would part.
    let mut permanent = vec![false; mesh.positions.len()];
    if sections.len() > 1 {
        let mut owner = vec![u32::MAX; mesh.positions.len()];
        for (s, section) in sections.iter().enumerate() {
            let start = section.first_index as usize;
            for i in &mesh.indices[start..start + section.index_count as usize] {
                let v = remap[*i as usize] as usize;
                if owner[v] == u32::MAX {
                    owner[v] = s as u32;
                } else if owner[v] != s as u32 {
                    permanent[v] = true;
                }
            }
        }
    }

    let mut out = ClusterMesh {
        positions: mesh.positions.clone(),
        normals: mesh.normals.clone(),
        uv0: mesh.uv0.clone(),
        section_count: sections.len() as u16,
        ..ClusterMesh::default()
    };
    let mut stats = BuildStats::default();
    for (s, section) in sections.iter().enumerate() {
        let start = section.first_index as usize;
        let indices = &mesh.indices[start..start + section.index_count as usize];
        if indices.is_empty() {
            continue;
        }
        build_section(
            &work,
            indices,
            s as u16,
            &mut permanent,
            &mut out,
            &mut stats,
            map,
        )?;
    }

    let bounds = sphere_bounds(&mesh.positions);
    (out.bounds_min, out.bounds_max) = bounds;
    stats.source_triangles = out.source_triangles();
    stats.clusters = out.clusters.len() as u32;
    stats.levels = out.level_count();
    stats.roots = out.clusters.iter().filter(|c| c.is_root()).count() as u32;
    stats.coarsest_triangles = out
        .clusters
        .iter()
        .filter(|c| c.is_root())
        .map(Cluster::triangle_count)
        .sum();
    stats.max_error = out.clusters.iter().map(|c| c.error).fold(0.0, f32::max);
    out.validate()
        .map_err(|e| GeometryBuildError::Input(format!("the builder made a bad mesh: {e}")))?;
    Ok((out, stats))
}

fn sphere_bounds(positions: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in positions {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (lo, hi)
}

/// Appends a cluster to the output, as a root until a group simplifies it, and returns its
/// place.
fn emit(
    out: &mut ClusterMesh,
    built: &Built,
    section: u16,
    level: u16,
    error: f32,
    lod_bounds: Sphere,
) -> usize {
    let first_index = out.indices.len() as u32;
    out.indices.extend_from_slice(&built.indices);
    out.clusters.push(Cluster {
        first_index,
        index_count: built.indices.len() as u32,
        section,
        level,
        bounds: built.bounds,
        cone_axis: built.cone_axis,
        cone_cutoff: built.cone_cutoff,
        error,
        lod_bounds,
        parent_error: f32::INFINITY,
        parent_bounds: lod_bounds,
    });
    out.clusters.len() - 1
}

fn build_section(
    work: &Work<'_>,
    indices: &[u32],
    section: u16,
    permanent: &mut [bool],
    out: &mut ClusterMesh,
    stats: &mut BuildStats,
    map: &dyn GroupMap,
) -> Result<(), GeometryBuildError> {
    let settings = work.settings;
    let mut pending: Vec<Pending> = Vec::new();
    for built in work.clusterize(indices)? {
        let place = emit(out, &built, section, 0, 0.0, built.bounds);
        pending.push(Pending {
            lod_bounds: built.bounds,
            indices: built.indices,
            error: 0.0,
            out: place,
        });
    }
    let mut level = 0u16;
    while pending.len() > 1 && settings.max_levels.is_none_or(|max| level < max) {
        level += 1;
        let groups = work.partition(&pending.iter().collect::<Vec<_>>());
        // A position used by clusters of two groups is on a boundary between groups: it is
        // held while both are simplified, so their simplified forms still meet.
        let mut locked = permanent.to_vec();
        {
            let mut owner: BTreeMap<u32, u32> = BTreeMap::new();
            for (g, group) in groups.iter().enumerate() {
                for cluster in group {
                    for i in &pending[*cluster].indices {
                        let v = work.remap[*i as usize];
                        match owner.get(&v) {
                            None => {
                                owner.insert(v, g as u32);
                            }
                            Some(other) if *other != g as u32 => locked[v as usize] = true,
                            Some(_) => {}
                        }
                    }
                }
            }
        }
        // The simplifier takes a lock a vertex, not a position.
        let vertex_locks: Vec<bool> = work.remap.iter().map(|v| locked[*v as usize]).collect();

        let mut next: Vec<Pending> = Vec::new();
        let mut simplified_any = false;
        let merged_of = |group: &[usize]| -> Vec<u32> {
            group
                .iter()
                .flat_map(|c| pending[*c].indices.iter().copied())
                .collect()
        };
        // The groups of a level are simplified and split apart, then put in order.
        let results = map.map(groups.len(), &|g| {
            GroupOutput((|| {
                let merged = merged_of(&groups[g]);
                let target = ((merged.len() / 3) as f32 * settings.simplify_ratio) as usize * 3;
                let (simplified, error) = work.simplify(&merged, &vertex_locks, target.max(3))?;
                let stuck = simplified.is_empty()
                    || simplified.len() as f32 > merged.len() as f32 * settings.stuck_ratio;
                if stuck {
                    return Ok(None);
                }
                Ok(Some((work.clusterize(&simplified)?, error)))
            })())
        });
        if results.len() != groups.len() {
            return Err(GeometryBuildError::Input(
                "the group map returned the wrong number of groups".into(),
            ));
        }
        for (group, result) in groups.iter().zip(results) {
            let Some((built_clusters, error)) = result.0? else {
                let merged = merged_of(group);
                // These clusters stay in every cut from here up, so what they touch must
                // never move again.
                stats.stuck_groups += 1;
                for i in &merged {
                    permanent[work.remap[*i as usize] as usize] = true;
                }
                continue;
            };
            simplified_any = true;
            let spheres: Vec<Sphere> = group.iter().map(|c| pending[*c].lod_bounds).collect();
            let group_bounds = sphere_of_spheres(&spheres);
            let group_error = group
                .iter()
                .map(|c| pending[*c].error)
                .fold(0.0f32, f32::max)
                + error;
            for cluster in group {
                let child = &mut out.clusters[pending[*cluster].out];
                child.parent_error = group_error;
                child.parent_bounds = group_bounds;
            }
            for built in built_clusters {
                let place = emit(out, &built, section, level, group_error, group_bounds);
                next.push(Pending {
                    indices: built.indices,
                    lod_bounds: group_bounds,
                    error: group_error,
                    out: place,
                });
            }
        }
        if !simplified_any {
            break;
        }
        pending = next;
    }
    Ok(())
}
