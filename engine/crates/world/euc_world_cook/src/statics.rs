//! The world cook's static meshes (WPART-35): [`build_static_meshes`] turns a world's placed
//! static mesh objects into one `static_meshes` payload ([`StaticMeshes`], `MSTM`) for each cell
//! and data layer that has any, and [`StaticMeshBuild::add_to_manifest`] lists them in the
//! world manifest. The client draws them through `euc_world_render::WorldStatics` (REND-31).
//!
//! Each object goes in the cell it is assigned to, whose loose bounds must hold its pivot, so
//! the client's cell frame holds every mesh; an object outside them is an error, never moved.
//! The bytes depend on the objects and never on the order they arrive in: a payload lists its
//! meshes by guid, and the payloads come in manifest order.
//!
//! Interiors (WPART-41): [`build_interior_static_meshes`] cooks the meshes inside a world's
//! interiors into one payload an interior, whose header names the interior's host cell, since the
//! client places them in the host's frame.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_math::{Quat, Vec3, WorldPos};
use euc_world::{
    CellId, DataLayerId, GridDesc, InteriorId, PayloadRecord, StaticMesh, StaticMeshes, WorldError,
    STATIC_MESHES_KIND,
};

use crate::{InteriorDesc, ManifestBuilder};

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
    #[error("object {guid}: interior {} is not in the world's interiors", .interior.0)]
    UnknownInterior { guid: u64, interior: InteriorId },
    #[error("object {guid}: its pivot is outside the bounds of its interior {}", .interior.0)]
    PivotOutsideInterior { guid: u64, interior: InteriorId },
    #[error("object {guid}: cell {cell} is not {host}, the host of its interior {}", .interior.0)]
    NotTheHost {
        guid: u64,
        interior: InteriorId,
        cell: CellId,
        host: CellId,
    },
    #[error("object {0}: it is in an interior and a data layer; interiors are base content")]
    LayerInInterior(u64),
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
        check_mesh(object)?;
        sets.entry((cell.morton_key(), cell, object.layer))
            .or_default()
            .push(object);
    }
    let mut payloads = Vec::with_capacity(sets.len());
    for ((_, cell, layer), set) in sets {
        let meshes = set.len();
        payloads.push(StaticMeshPayload {
            cell,
            layer,
            asset: static_meshes_asset_id(world, cell, layer),
            bytes: encode_set(cell, set)?,
            meshes,
        });
    }
    Ok(StaticMeshBuild { payloads })
}

/// Refuses a mesh no payload may hold (a zero id or scale, a rotation off unit length), by its
/// guid.
fn check_mesh(object: &StaticMeshObject) -> Result<(), StaticMeshError> {
    StaticMeshes {
        cell: object.cell,
        meshes: vec![object.static_mesh()],
    }
    .encode()
    .map(|_| ())
    .map_err(|source| StaticMeshError::Mesh {
        guid: object.guid,
        source,
    })
}

/// The payload of a set of objects that each passed [`check_mesh`], in guid order.
fn encode_set(cell: CellId, mut set: Vec<&StaticMeshObject>) -> Result<Vec<u8>, StaticMeshError> {
    set.sort_by_key(|object| object.guid);
    let meshes = set.iter().map(|o| o.static_mesh()).collect::<Vec<_>>();
    // Every mesh passed alone, so only the count can fail here.
    StaticMeshes { cell, meshes }
        .encode()
        .map_err(|source| StaticMeshError::Mesh {
            guid: set[0].guid,
            source,
        })
}

/// The manifest's record of a `static_meshes` payload.
fn payload_record(asset: AssetId, layer: Option<DataLayerId>, bytes: &[u8]) -> PayloadRecord {
    let len = bytes.len() as u32;
    PayloadRecord {
        kind: STATIC_MESHES_KIND,
        layer,
        asset,
        level: 0,
        stored_bytes: len,
        raw_bytes: len,
    }
}

/// The meshes and materials an encoded payload names.
fn payload_needs(bytes: &[u8]) -> BTreeSet<AssetId> {
    StaticMeshes::decode(bytes)
        .map(|decoded| {
            decoded
                .meshes
                .iter()
                .flat_map(|m| [m.mesh, m.material])
                .filter(|asset| *asset != AssetId::NONE)
                .collect()
        })
        .unwrap_or_default()
}

/// One static mesh object inside an interior (WPART-41).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InteriorStaticMesh {
    pub interior: InteriorId,
    /// The object. Its cell is the interior's host and it is in no data layer.
    pub mesh: StaticMeshObject,
}

/// One interior's cooked `static_meshes` payload.
#[derive(Clone, PartialEq, Debug)]
pub struct InteriorStaticPayload {
    pub interior: InteriorId,
    /// The interior's host cell, which the payload's header names.
    pub host: CellId,
    /// A sub-asset of the world: [`interior_static_meshes_asset_id`].
    pub asset: AssetId,
    /// The encoded [`StaticMeshes`].
    pub bytes: Vec<u8>,
    pub meshes: usize,
}

/// Result of [`build_interior_static_meshes`].
#[derive(Clone, PartialEq, Debug, Default)]
pub struct InteriorStaticBuild {
    /// One payload per interior with meshes, ascending by interior.
    pub payloads: Vec<InteriorStaticPayload>,
}

/// The asset id of an interior's `static_meshes` payload: the sub-asset
/// `static_meshes/interior/<id>` of `world`.
pub fn interior_static_meshes_asset_id(world: AssetId, interior: InteriorId) -> AssetId {
    AssetId::derive(world, &format!("static_meshes/interior/{}", interior.0))
}

/// Cooks the `static_meshes` payloads of the interiors of the world `world` on `grid`: one for
/// each interior with meshes, listing them by guid. An interior without any has no payload.
///
/// Host cells come from [`GridDesc::assign`], and each object's [`StaticMeshObject::cell`] must
/// be its interior's host. Its pivot must be inside the interior's bounds. The interiors
/// themselves are checked by [`ManifestBuilder::finish`], not here.
pub fn build_interior_static_meshes(
    grid: &GridDesc,
    world: AssetId,
    interiors: &[InteriorDesc],
    objects: &[InteriorStaticMesh],
) -> Result<InteriorStaticBuild, StaticMeshError> {
    // The first of an id, as the world cook looks it up; `finish` refuses two that differ.
    let bounds: BTreeMap<InteriorId, _> =
        interiors.iter().rev().map(|i| (i.id, i.bounds)).collect();
    let mut seen = BTreeSet::new();
    let mut sets: BTreeMap<InteriorId, (CellId, Vec<&StaticMeshObject>)> = BTreeMap::new();
    for InteriorStaticMesh { interior, mesh } in objects {
        let (interior, guid, cell) = (*interior, mesh.guid, mesh.cell);
        if !seen.insert(guid) {
            return Err(StaticMeshError::DuplicateGuid(guid));
        }
        let Some(&bounds) = bounds.get(&interior) else {
            return Err(StaticMeshError::UnknownInterior { guid, interior });
        };
        if mesh.layer.is_some() {
            return Err(StaticMeshError::LayerInInterior(guid));
        }
        if !bounds.contains_point(mesh.position) {
            return Err(StaticMeshError::PivotOutsideInterior { guid, interior });
        }
        let host = grid.assign(bounds).cell;
        if cell != host {
            return Err(StaticMeshError::NotTheHost {
                guid,
                interior,
                cell,
                host,
            });
        }
        check_mesh(mesh)?;
        sets.entry(interior)
            .or_insert_with(|| (host, Vec::new()))
            .1
            .push(mesh);
    }
    let mut payloads = Vec::with_capacity(sets.len());
    for (interior, (host, set)) in sets {
        let meshes = set.len();
        payloads.push(InteriorStaticPayload {
            interior,
            host,
            asset: interior_static_meshes_asset_id(world, interior),
            bytes: encode_set(host, set)?,
            meshes,
        });
    }
    Ok(InteriorStaticBuild { payloads })
}

impl InteriorStaticBuild {
    /// Lists every payload in the world manifest as its interior's `static_meshes` payload, and
    /// the meshes and materials it names as the interior's dependencies. The interiors are
    /// added apart, with [`ManifestBuilder::add_interior`].
    pub fn add_to_manifest(&self, builder: &mut ManifestBuilder) {
        for payload in &self.payloads {
            builder.add_interior_payload(
                payload.interior,
                payload_record(payload.asset, None, &payload.bytes),
            );
            for asset in payload_needs(&payload.bytes) {
                builder.add_interior_dependency(payload.interior, asset);
            }
        }
    }
}

impl StaticMeshBuild {
    /// Lists every payload in the world manifest as its cell's `static_meshes` payload, in its
    /// layer, and the meshes and materials of base content as the cell's dependencies. A
    /// layer's meshes are not: the cell would hold them while the layer is off.
    pub fn add_to_manifest(&self, manifest: &mut ManifestBuilder) {
        for payload in &self.payloads {
            manifest.add_payload(
                payload.cell,
                payload_record(payload.asset, payload.layer, &payload.bytes),
            );
        }
        for payload in self.payloads.iter().filter(|p| p.layer.is_none()) {
            for asset in payload_needs(&payload.bytes) {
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

    #[test]
    fn an_interiors_meshes_are_one_payload_in_its_hosts_frame() {
        use euc_math::DAabb;

        let grid = GridDesc::default();
        let world = AssetId(0xE0);
        let host = CellId::new(0, 512, 512, 0).unwrap();
        let room = |id: u32, x: f64| InteriorDesc {
            id: InteriorId(id),
            bounds: DAabb {
                min: WorldPos(DVec3::new(x, 0.0, 5.0)),
                max: WorldPos(DVec3::new(x + 10.0, 4.0, 15.0)),
            },
        };
        let interiors = [room(2, 40.0), room(1, 10.0), room(3, 60.0)];
        let inside = |interior: u32, guid: u64, x: f64| InteriorStaticMesh {
            interior: InteriorId(interior),
            mesh: object(guid, host, x, None),
        };
        let objects = [inside(2, 7, 41.0), inside(1, 9, 11.0), inside(1, 3, 12.0)];
        let build = build_interior_static_meshes(&grid, world, &interiors, &objects).unwrap();
        // The third room has no meshes, so no payload.
        let sets: Vec<_> = build
            .payloads
            .iter()
            .map(|p| (p.interior.0, p.host, p.meshes))
            .collect();
        assert_eq!(sets, [(1, host, 2), (2, host, 1)]);
        assert_eq!(
            build.payloads[0].asset,
            AssetId::derive(world, "static_meshes/interior/1")
        );
        let first = StaticMeshes::decode(&build.payloads[0].bytes).unwrap();
        assert_eq!(first.cell, host);
        assert_eq!(
            first.meshes[0].position, objects[2].mesh.position,
            "by guid"
        );
        let mut other = (interiors, objects);
        other.0.reverse();
        other.1.reverse();
        assert_eq!(
            build_interior_static_meshes(&grid, world, &other.0, &other.1).unwrap(),
            build
        );

        let refuse = |objects: &[InteriorStaticMesh]| {
            build_interior_static_meshes(&grid, world, &interiors, objects).unwrap_err()
        };
        assert_eq!(
            refuse(&[inside(1, 5, 11.0), inside(2, 5, 41.0)]),
            StaticMeshError::DuplicateGuid(5)
        );
        assert_eq!(
            refuse(&[inside(9, 5, 11.0)]),
            StaticMeshError::UnknownInterior {
                guid: 5,
                interior: InteriorId(9)
            }
        );
        assert_eq!(
            refuse(&[inside(1, 5, 20.5)]),
            StaticMeshError::PivotOutsideInterior {
                guid: 5,
                interior: InteriorId(1)
            }
        );
        let mut layered = inside(1, 5, 11.0);
        layered.mesh.layer = Some(DataLayerId(3));
        assert_eq!(refuse(&[layered]), StaticMeshError::LayerInInterior(5));
        let mut elsewhere = inside(1, 5, 11.0);
        elsewhere.mesh.cell = CellId::new(0, 513, 512, 0).unwrap();
        assert_eq!(
            refuse(&[elsewhere]),
            StaticMeshError::NotTheHost {
                guid: 5,
                interior: InteriorId(1),
                cell: elsewhere.mesh.cell,
                host
            }
        );
        let mut zero = inside(1, 5, 11.0);
        zero.mesh.scale = Vec3::new(0.0, 1.0, 1.0);
        assert!(matches!(
            refuse(&[zero]),
            StaticMeshError::Mesh { guid: 5, .. }
        ));
    }
}
