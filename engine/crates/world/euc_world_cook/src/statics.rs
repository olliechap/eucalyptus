//! The world cook's static meshes (WPART-35): [`build_static_meshes`] turns a world's placed
//! static mesh objects into one `static_meshes` payload ([`StaticMeshes`], `MSTM`) for each cell
//! and data layer that has any, and [`StaticMeshBuild::add_to_manifest`] lists them in the
//! world manifest. The client draws them through `euc_world_render::WorldStatics` (REND-31).
//!
//! Each object goes in the cell it is assigned to, whose loose bounds must hold its pivot, so
//! the client's cell frame holds every mesh; an object outside them is an error, never moved.
//! The bytes depend on the objects and never on the order they arrive in: a payload lists its
//! meshes by guid, and the payloads come in manifest order.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_math::{Quat, Vec3, WorldPos};
use euc_world::{
    CellId, DataLayerId, GridDesc, PayloadRecord, StaticMesh, StaticMeshes, WorldError,
    STATIC_MESHES_KIND,
};

use crate::ManifestBuilder;

/// One static mesh object of a world, as the world cook reads it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StaticMeshObject {
    /// The object's persistent identity (`EntityGuid`'s value). Unique in the world.
    pub guid: u64,
    /// The cell the object is assigned to ([`crate::assign_objects`]).
    pub cell: CellId,
    /// The data layer the object belongs to, or `None` for base content.
    pub layer: Option<DataLayerId>,
    /// The cooked mesh.
    pub mesh: AssetId,
    /// The material it is drawn with; [`AssetId::NONE`] is the default material.
    pub material: AssetId,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
    /// The renderer's instance flags.
    pub flags: u32,
}

impl StaticMeshObject {
    fn static_mesh(&self) -> StaticMesh {
        StaticMesh {
            mesh: self.mesh,
            material: self.material,
            position: self.position,
            rotation: self.rotation,
            scale: self.scale,
            flags: self.flags,
        }
    }
}

/// One cooked `static_meshes` payload.
#[derive(Clone, PartialEq, Debug)]
pub struct StaticMeshPayload {
    pub cell: CellId,
    pub layer: Option<DataLayerId>,
    /// A sub-asset of the world: [`static_meshes_asset_id`].
    pub asset: AssetId,
    /// The encoded [`StaticMeshes`].
    pub bytes: Vec<u8>,
    pub meshes: usize,
}

/// Result of [`build_static_meshes`].
#[derive(Clone, PartialEq, Debug, Default)]
pub struct StaticMeshBuild {
    /// One payload per cell and layer with meshes: by cell in manifest order
    /// ([`CellId::morton_key`]), base content before its layers, layers ascending.
    pub payloads: Vec<StaticMeshPayload>,
}

/// Why a world's static meshes cannot be cooked.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum StaticMeshError {
    #[error("object {guid}: cell {cell} is not in the world's grid")]
    CellOutsideGrid { guid: u64, cell: CellId },
    #[error("object {guid}: its pivot is outside the loose bounds of its cell {cell}")]
    PivotOutsideCell { guid: u64, cell: CellId },
    #[error("object {0} is listed twice")]
    DuplicateGuid(u64),
    #[error("object {guid}: {source}")]
    Mesh { guid: u64, source: WorldError },
}

/// The asset id of a cell's `static_meshes` payload: a sub-asset of `world`,
/// `static_meshes/<cell>` for base content and `static_meshes/<cell>/layer/<id>` for a layer.
pub fn static_meshes_asset_id(world: AssetId, cell: CellId, layer: Option<DataLayerId>) -> AssetId {
    let name = match layer {
        None => format!("static_meshes/{cell}"),
        Some(layer) => format!("static_meshes/{cell}/layer/{}", layer.0),
    };
    AssetId::derive(world, &name)
}

/// Cooks the `static_meshes` payloads of the world `world` on `grid`.
pub fn build_static_meshes(
    grid: &GridDesc,
    world: AssetId,
    objects: &[StaticMeshObject],
) -> Result<StaticMeshBuild, StaticMeshError> {
    let mut seen = BTreeSet::new();
    // Keyed by Morton key first, so the payloads come in manifest order.
    let mut sets: BTreeMap<(u64, CellId, Option<DataLayerId>), Vec<&StaticMeshObject>> =
        BTreeMap::new();
    for object in objects {
        let (guid, cell) = (object.guid, object.cell);
        if !seen.insert(guid) {
            return Err(StaticMeshError::DuplicateGuid(guid));
        }
        if !grid.contains_cell(cell) {
            return Err(StaticMeshError::CellOutsideGrid { guid, cell });
        }
        if !cell.loose_bounds(grid).contains_point(object.position) {
            return Err(StaticMeshError::PivotOutsideCell { guid, cell });
        }
        // A mesh no payload may hold (a zero id or scale, a rotation off unit length) is
        // refused here, by its guid.
        StaticMeshes {
            cell,
            meshes: vec![object.static_mesh()],
        }
        .encode()
        .map_err(|source| StaticMeshError::Mesh { guid, source })?;
        sets.entry((cell.morton_key(), cell, object.layer))
            .or_default()
            .push(object);
    }
    let mut payloads = Vec::with_capacity(sets.len());
    for ((_, cell, layer), mut set) in sets {
        set.sort_by_key(|object| object.guid);
        let meshes = set.iter().map(|o| o.static_mesh()).collect::<Vec<_>>();
        let count = meshes.len();
        // Every mesh passed alone above, so only the count can fail here.
        let bytes =
            StaticMeshes { cell, meshes }
                .encode()
                .map_err(|source| StaticMeshError::Mesh {
                    guid: set[0].guid,
                    source,
                })?;
        payloads.push(StaticMeshPayload {
            cell,
            layer,
            asset: static_meshes_asset_id(world, cell, layer),
            bytes,
            meshes: count,
        });
    }
    Ok(StaticMeshBuild { payloads })
}

impl StaticMeshBuild {
    /// Lists every payload in the world manifest as its cell's `static_meshes` payload, in its
    /// layer, and the meshes and materials of base content as the cell's dependencies. A
    /// layer's meshes are not: the cell would hold them while the layer is off.
    pub fn add_to_manifest(&self, manifest: &mut ManifestBuilder) {
        for payload in &self.payloads {
            let len = payload.bytes.len() as u32;
            manifest.add_payload(
                payload.cell,
                PayloadRecord {
                    kind: STATIC_MESHES_KIND,
                    layer: payload.layer,
                    asset: payload.asset,
                    level: 0,
                    stored_bytes: len,
                    raw_bytes: len,
                },
            );
        }
        for payload in self.payloads.iter().filter(|p| p.layer.is_none()) {
            let Ok(decoded) = StaticMeshes::decode(&payload.bytes) else {
                continue;
            };
            let needs: BTreeSet<AssetId> = decoded
                .meshes
                .iter()
                .flat_map(|m| [m.mesh, m.material])
                .filter(|asset| *asset != AssetId::NONE)
                .collect();
            for asset in needs {
                manifest.add_dependency(payload.cell, asset);
            }
        }
    }

    /// The payload of `cell` in `layer`.
    pub fn payload(&self, cell: CellId, layer: Option<DataLayerId>) -> Option<&StaticMeshPayload> {
        self.payloads
            .iter()
            .find(|p| p.cell == cell && p.layer == layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    fn object(guid: u64, cell: CellId, x: f64, layer: Option<DataLayerId>) -> StaticMeshObject {
        let b = cell.bounds(&GridDesc::default());
        StaticMeshObject {
            guid,
            cell,
            layer,
            mesh: AssetId(0xA0 + u128::from(guid % 2)),
            material: AssetId::NONE,
            position: WorldPos(DVec3::new(b.min.0.x + x, 2.0, b.min.0.z + 10.0)),
            rotation: Quat::IDENTITY,
            scale: Vec3::new(1.0, 1.0, 1.0),
            flags: 1,
        }
    }

    #[test]
    fn one_payload_per_cell_and_layer_whatever_the_order() {
        let grid = GridDesc::default();
        let world = AssetId(0xE0);
        let a = CellId::new(0, 512, 512, 0).unwrap();
        let b = CellId::new(0, 513, 512, 0).unwrap();
        let night = Some(DataLayerId(3));
        let objects = [
            object(4, b, 30.0, None),
            object(1, a, 10.0, None),
            object(3, a, 20.0, night),
            object(2, a, 40.0, None),
        ];
        let build = build_static_meshes(&grid, world, &objects).unwrap();
        let sets: Vec<_> = build
            .payloads
            .iter()
            .map(|p| (p.cell, p.layer, p.meshes))
            .collect();
        assert_eq!(sets, [(a, None, 2), (a, night, 1), (b, None, 1)]);
        let mut reversed = objects;
        reversed.reverse();
        assert_eq!(build_static_meshes(&grid, world, &reversed).unwrap(), build);
        let base = StaticMeshes::decode(&build.payload(a, None).unwrap().bytes).unwrap();
        assert_eq!(base.cell, a);
        assert_eq!(base.meshes[0].position, objects[1].position, "by guid");
        assert_ne!(
            build.payload(a, None).unwrap().asset,
            build.payload(a, night).unwrap().asset
        );
    }

    #[test]
    fn a_pivot_outside_its_cell_or_a_bad_mesh_is_refused() {
        let grid = GridDesc::default();
        let a = CellId::new(0, 512, 512, 0).unwrap();
        // Half a cell past the edge is still in the loose bounds; further is not.
        assert!(build_static_meshes(&grid, AssetId(1), &[object(1, a, 191.0, None)]).is_ok());
        assert_eq!(
            build_static_meshes(&grid, AssetId(1), &[object(1, a, 193.0, None)]),
            Err(StaticMeshError::PivotOutsideCell { guid: 1, cell: a })
        );
        assert_eq!(
            build_static_meshes(
                &grid,
                AssetId(1),
                &[object(5, a, 1.0, None), object(5, a, 2.0, None)]
            ),
            Err(StaticMeshError::DuplicateGuid(5))
        );
        let mut zero = object(7, a, 1.0, None);
        zero.scale = Vec3::new(0.0, 1.0, 1.0);
        let err =
            build_static_meshes(&grid, AssetId(1), &[object(6, a, 2.0, None), zero]).unwrap_err();
        assert!(
            matches!(err, StaticMeshError::Mesh { guid: 7, .. }),
            "{err}"
        );
    }
}
