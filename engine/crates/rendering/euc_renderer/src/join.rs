//! Joining still shapes (REND-60): many meshes that share a material become one mesh, or one a
//! block of the map, so a place built from code costs a few draws instead of one a shape.
//!
//! [`MeshJoiner`] takes each shape with its place in the world and a key, usually its
//! [`MaterialId`]. It sorts them into square blocks so culling still drops what is out of view,
//! and keeps each block's vertices relative to the block's own origin, so a map far from the
//! world origin loses nothing. What moves, or must be hidden or removed alone, stays an instance
//! of its own.

use std::collections::BTreeMap;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_rhi::Device;

use crate::mesh::{GeometryId, MeshData};
use crate::scene::{GpuScene, InstanceDesc, InstanceId, MaterialId};
use crate::RenderError;

impl MeshData {
    /// Adds `other`, scaled, then rotated, then moved to `position`, to this mesh. Normals and
    /// tangents follow; a scale that mirrors keeps the triangles facing out. What only one of
    /// the two has is filled in on the other: computed normals, UVs of 0, a second UV set equal
    /// to the first, no tangents, white. Submeshes are dropped: the joined mesh is one part.
    /// Refuses skinned and invalid meshes, a place that is not finite, and more vertices than an
    /// index can name, and then changes nothing.
    pub fn append(
        &mut self,
        other: &MeshData,
        position: Vec3,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), RenderError> {
        other.validate()?;
        if self.is_skinned() || other.is_skinned() {
            return Err(RenderError::BadMesh(
                "skinned meshes are not joined: their joints move them apart".into(),
            ));
        }
        let place = |p: Vec3| position + rotation.rotate(mul(p, scale));
        let placed: Vec<[f32; 3]> = other
            .positions
            .iter()
            .map(|p| {
                let p = place(Vec3::new(p[0], p[1], p[2]));
                [p.x, p.y, p.z]
            })
            .collect();
        if placed.iter().flatten().any(|v| !v.is_finite()) {
            return Err(RenderError::BadMesh(
                "a joined position is not finite".into(),
            ));
        }
        let (had, add) = (self.positions.len(), placed.len());
        let Ok(base) = u32::try_from(had) else {
            return Err(RenderError::BadMesh("too many vertices to join".into()));
        };
        if u32::try_from(had + add).is_err() {
            return Err(RenderError::BadMesh("too many vertices to join".into()));
        }

        // The inverse transpose of a scale, up to a positive factor, so a flat scale (0 on an
        // axis) still has a normal.
        let inverse = Vec3::new(scale.y * scale.z, scale.z * scale.x, scale.x * scale.y);
        let mirrored = scale.x * scale.y * scale.z < 0.0;
        let turn = |n: [f32; 3], by: Vec3| {
            let n = rotation
                .rotate(mul(Vec3::new(n[0], n[1], n[2]), by))
                .normalize_or_zero();
            [n.x, n.y, n.z]
        };
        let outward = if mirrored { inverse * -1.0 } else { inverse };
        if self.normals.is_empty() && had > 0 {
            self.normals = self.computed_normals();
        }
        let computed;
        let normals = if other.normals.is_empty() {
            computed = other.computed_normals();
            &computed
        } else {
            &other.normals
        };
        self.normals
            .extend(normals.iter().map(|n| turn(*n, outward)));

        // The second UV set before the first: its default is the first.
        if !self.uv1.is_empty() || !other.uv1.is_empty() {
            if self.uv1.is_empty() {
                self.uv1 = self.uvs.clone();
                self.uv1.resize(had, [0.0; 2]);
            }
            let theirs = if other.uv1.is_empty() {
                &other.uvs
            } else {
                &other.uv1
            };
            self.uv1.extend(theirs);
            self.uv1.resize(had + add, [0.0; 2]);
        }
        join(&mut self.uvs, &other.uvs, had, add, [0.0; 2]);
        let sign = if mirrored { -1.0 } else { 1.0 };
        let tangents: Vec<[f32; 4]> = other
            .tangents
            .iter()
            .map(|t| {
                let [x, y, z] = turn([t[0], t[1], t[2]], scale);
                [x, y, z, t[3] * sign]
            })
            .collect();
        join(&mut self.tangents, &tangents, had, add, [0.0; 4]);
        join(&mut self.colors, &other.colors, had, add, [1.0; 4]);

        self.positions.extend(placed);
        self.indices.reserve(other.indices.len());
        for tri in other.indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| base + i);
            self.indices
                .extend(if mirrored { [a, c, b] } else { [a, b, c] });
        }
        self.submeshes.clear();
        Ok(())
    }
}

fn mul(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

/// `ours` (for `had` vertices) then `theirs` (for `add`), each filled with `default` when empty;
/// still empty when both are.
fn join<T: Copy>(ours: &mut Vec<T>, theirs: &[T], had: usize, add: usize, default: T) {
    if ours.is_empty() && theirs.is_empty() {
        return;
    }
    ours.resize(had, default);
    ours.extend(theirs);
    ours.resize(had + add, default);
}

/// One mesh [`MeshJoiner::finish`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct JoinedMesh<K> {
    pub key: K,
    /// Where the mesh's own origin is in the world.
    pub origin: WorldPos,
    pub mesh: MeshData,
    /// Shapes joined into it.
    pub shapes: u32,
}

/// A joined mesh in the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoinedInstance {
    pub instance: InstanceId,
    pub geometry: GeometryId,
}

/// Joins still shapes by key and block of the map. The key is what they must share: the
/// [`MaterialId`], or it with anything else that keeps shapes apart, such as their instance
/// flags. Shapes are joined in the order they are added, and the same shapes give the same
/// meshes.
#[derive(Clone, Debug)]
pub struct MeshJoiner<K> {
    block_m: f64,
    joined: BTreeMap<(K, [i64; 3]), JoinedMesh<K>>,
}

impl<K: Ord + Clone> MeshJoiner<K> {
    /// Joins into blocks `block_m` metres on a side; 0 (or a size that is not finite) makes one
    /// mesh a key. Smaller blocks cull better and draw more: 16 to 64 m suits most maps. A shape
    /// goes whole into the block its position is in.
    pub fn new(block_m: f32) -> Self {
        Self {
            block_m: if block_m.is_finite() && block_m > 0.0 {
                f64::from(block_m)
            } else {
                0.0
            },
            joined: BTreeMap::new(),
        }
    }

    /// Adds `mesh` at a place in the world. Refuses what [`MeshData::append`] refuses, and then
    /// changes nothing.
    pub fn add(
        &mut self,
        key: K,
        mesh: &MeshData,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), RenderError> {
        let p = position.0;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(RenderError::BadMesh(
                "a joined position is not finite".into(),
            ));
        }
        let (block, origin) = if self.block_m > 0.0 {
            let at = [p.x, p.y, p.z].map(|v| (v / self.block_m).floor());
            let [x, y, z] = at.map(|v| (v + 0.5) * self.block_m);
            (at.map(|v| v as i64), WorldPos(DVec3::new(x, y, z)))
        } else {
            ([0; 3], position)
        };
        let at = (key.clone(), block);
        if let Some(joined) = self.joined.get_mut(&at) {
            let local = position.relative_to(joined.origin);
            joined.mesh.append(mesh, local, rotation, scale)?;
            joined.shapes += 1;
        } else {
            let mut joined = MeshData::default();
            joined.append(mesh, position.relative_to(origin), rotation, scale)?;
            self.joined.insert(
                at,
                JoinedMesh {
                    key,
                    origin,
                    mesh: joined,
                    shapes: 1,
                },
            );
        }
        Ok(())
    }

    /// The meshes, in key order, then block order.
    pub fn finish(self) -> Vec<JoinedMesh<K>> {
        self.joined.into_values().collect()
    }
}

impl<K> JoinedMesh<K> {
    /// Uploads the mesh and spawns it with `material` and the instance flags `flags`, such as
    /// [`crate::FLAG_CAST_SHADOW`].
    pub fn spawn(
        &self,
        device: &Device,
        scene: &mut GpuScene,
        material: MaterialId,
        flags: u32,
    ) -> Result<JoinedInstance, RenderError> {
        let mesh = scene.meshes_mut().upload(device, &self.mesh)?;
        let geometry = match scene.meshes_mut().single(mesh) {
            Ok(geometry) => geometry,
            Err(e) => {
                scene.meshes_mut().remove(mesh);
                return Err(e);
            }
        };
        let mut desc = InstanceDesc::new(geometry, self.origin);
        desc.material = material;
        desc.flags = flags;
        match scene.spawn(desc) {
            Ok(instance) => Ok(JoinedInstance { instance, geometry }),
            Err(e) => {
                scene.meshes_mut().release_geometry(geometry);
                Err(e)
            }
        }
    }
}

impl JoinedInstance {
    /// Removes the mesh from the scene and frees its buffers' ranges, as when the next run makes
    /// a new map.
    pub fn despawn(self, scene: &mut GpuScene) {
        scene.despawn(self.instance);
        scene.meshes_mut().release_geometry(self.geometry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(mesh: &MeshData) -> f32 {
        let v = |i: u32| {
            let p = mesh.positions[i as usize];
            Vec3::new(p[0], p[1], p[2])
        };
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| v(t[0]).dot(v(t[1]).cross(v(t[2]))) / 6.0)
            .sum()
    }

    fn faces_agree(mesh: &MeshData) {
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| {
                let p = mesh.positions[i as usize];
                Vec3::new(p[0], p[1], p[2])
            });
            let n = mesh.normals[t[0] as usize];
            assert!((b - a).cross(c - a).dot(Vec3::new(n[0], n[1], n[2])) > 0.0);
        }
    }

    #[test]
    fn appended_shapes_keep_their_place_size_and_facing() {
        let mut mesh = MeshData::default();
        let quarter = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
        mesh.append(&MeshData::cube(0.5), Vec3::ZERO, Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        mesh.append(
            &MeshData::cube(0.5),
            Vec3::X * 5.0,
            quarter,
            Vec3::new(2.0, 1.0, 4.0),
        )
        .unwrap();
        // Mirrored: still 1 m³ facing out.
        mesh.append(
            &MeshData::cube(0.5),
            Vec3::Z * 9.0,
            Quat::IDENTITY,
            Vec3::new(-1.0, 1.0, 1.0),
        )
        .unwrap();
        mesh.validate().unwrap();
        faces_agree(&mesh);
        assert!((volume(&mesh) - 10.0).abs() < 1e-3);
        assert_eq!((mesh.positions.len(), mesh.indices.len()), (72, 108));
        // The turned box is 4 m along X.
        let far = mesh.positions[24..48]
            .iter()
            .map(|p| p[0])
            .fold(0.0, f32::max);
        assert!((far - 7.0).abs() < 1e-5);
        for (n, t) in mesh.normals.iter().zip(&mesh.tangents) {
            let n = Vec3::new(n[0], n[1], n[2]);
            assert!(n.dot(Vec3::new(t[0], t[1], t[2])).abs() < 1e-5);
        }
        assert_eq!((mesh.tangents[0][3], mesh.tangents[48][3]), (-1.0, 1.0));
    }

    #[test]
    fn what_one_shape_lacks_is_filled_in_and_the_result_is_valid_either_way_round() {
        let bare = MeshData::new(
            vec![[0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
            vec![0, 1, 2],
        );
        let mut full = MeshData::cube(0.5).colored([0.5, 0.25, 0.0, 1.0]);
        full.uv1 = vec![[0.75; 2]; 24];
        let place = (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
        for (first, second, bare_at) in [(&bare, &full, 0), (&full, &bare, 24)] {
            let mut mesh = MeshData::default();
            mesh.append(first, place.0, place.1, place.2).unwrap();
            mesh.append(second, place.0, place.1, place.2).unwrap();
            mesh.validate().unwrap();
            assert_eq!(mesh.normals[bare_at], [0.0, 1.0, 0.0]);
            assert_eq!(mesh.colors[bare_at], [1.0; 4]);
            assert_eq!((mesh.uvs[bare_at], mesh.uv1[bare_at]), ([0.0; 2], [0.0; 2]));
            assert_eq!(mesh.tangents[bare_at], [0.0; 4]);
            assert_eq!(mesh.colors[if bare_at == 0 { 3 } else { 0 }][0], 0.5);
            assert_eq!((mesh.uv1.len(), mesh.colors.len()), (27, 27));
        }
    }

    #[test]
    fn a_refused_shape_changes_nothing() {
        let mut joiner = MeshJoiner::new(0.0);
        let cube = MeshData::cube(0.5);
        let at = WorldPos::ORIGIN;
        joiner.add(0, &cube, at, Quat::IDENTITY, Vec3::ONE).unwrap();
        let mut skinned = cube.clone();
        skinned.joints = vec![[0; 4]; 24];
        skinned.weights = vec![[1.0, 0.0, 0.0, 0.0]; 24];
        let nan = WorldPos(DVec3::new(f64::NAN, 0.0, 0.0));
        let big = Vec3::new(f32::INFINITY, 1.0, 1.0);
        for refused in [
            joiner.add(0, &skinned, at, Quat::IDENTITY, Vec3::ONE),
            joiner.add(0, &MeshData::default(), at, Quat::IDENTITY, Vec3::ONE),
            joiner.add(0, &cube, nan, Quat::IDENTITY, Vec3::ONE),
            joiner.add(1, &cube, at, Quat::IDENTITY, big),
        ] {
            assert!(refused.is_err());
        }
        let out = joiner.finish();
        assert_eq!((out.len(), out[0].shapes), (1, 1));
        assert_eq!(out[0].mesh, cube);
    }

    #[test]
    fn shapes_join_by_key_and_block_and_stay_exact_far_from_the_world_origin() {
        let mut joiner = MeshJoiner::new(32.0);
        let cube = MeshData::cube(0.5);
        let far = 4_000_000.0;
        for i in 0..64 {
            let at = WorldPos(DVec3::new(far + f64::from(i) + 0.25, 0.0, -1.0));
            joiner
                .add(i % 2, &cube, at, Quat::IDENTITY, Vec3::ONE)
                .unwrap();
        }
        let out = joiner.finish();
        // Two keys, two blocks along X.
        assert_eq!(out.len(), 4);
        assert_eq!(
            out.iter().map(|j| (j.key, j.shapes)).collect::<Vec<_>>(),
            [(0, 16), (0, 16), (1, 16), (1, 16)]
        );
        let first = out[0].origin.0.x + f64::from(out[0].mesh.positions[0][0]);
        assert_eq!(first, far + 0.75);
        for j in &out {
            assert!(j.mesh.positions.iter().flatten().all(|v| v.abs() <= 17.0));
        }
        // Without blocks, one mesh a key.
        let mut one = MeshJoiner::new(0.0);
        for x in [0.0, 500.0] {
            let at = WorldPos(DVec3::new(x, 0.0, 0.0));
            one.add((), &cube, at, Quat::IDENTITY, Vec3::ONE).unwrap();
        }
        assert_eq!(one.finish().len(), 1);
    }
}
