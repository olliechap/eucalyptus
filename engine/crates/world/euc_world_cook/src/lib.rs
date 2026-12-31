//! `euc_world_cook`: the cook side of world partition. It turns a world's placed objects into
//! cells, and later into the cell manifest, cell payloads and HLOD proxies.
//!
//! Built so far: [`assign_objects`], which sorts placed objects into cells (WPART-01),
//! [`ManifestBuilder`], which writes the world manifest (WPART-02), and [`build_hlod`], which
//! builds the HLOD proxy of every cell that has content below it (WPART-08), with a
//! baked material atlas when asked (WPART-16).
//! [`EntityPayloadBuilder`] writes a cell's entity payload; [`LevelBuilder`] and
//! [`InstanceListBuilder`] write cooked levels and the instances that place them, and
//! [`check_instances`] checks what they expand to (WPART-11). [`build_static_meshes`] writes
//! each cell's and data layer's `static_meshes` payload (WPART-35), and
//! [`build_static_colliders`] its `static_colliders` payload (PHYS-06c). [`build_static_lighting`]
//! writes each cell's `static_lighting` payload and [`bake_colour`] a material's one colour, for the
//! light bake (LGT-68).
//!
//! Cook output is deterministic: the same objects give the same result whatever order they
//! arrive in.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod cell_cook;
mod colliders;
mod entities;
mod hlod;
mod hlod_atlas;
mod hlod_cache;
mod instances;
mod lights;
mod manifest;
mod material_colour;
mod regions;
mod statics;
mod world_command;

#[cfg(feature = "tools")]
pub use agent_surface::{
    install_partition, install_partition_with_io, GeneratedProp, SessionPartition, WorldSurface,
    GENERATED_LAYER, WORLD_INVARIANTS,
};
pub use cell_cook::{
    CellCook, CellCookError, CellEntityCooker, CELL_ENTITIES_STEP_NAME, CELL_ENTITIES_STEP_VERSION,
};
pub use colliders::{
    build_static_colliders, scale_cooked_shape, static_colliders_asset_id, ColliderShape,
    StaticColliderBuild, StaticColliderError, StaticColliderObject, StaticColliderPayload,
};
pub use entities::{EntityPayloadBuilder, EntityPayloadError};
pub use hlod::{
    build_hlod, hlod_asset_ids, HlodBuild, HlodError, HlodMeshes, HlodProxy, HlodProxyStats,
    HlodSettings, HlodSource, HLOD_ATLAS_PX_DEFAULT,
};
pub use hlod_atlas::{
    hlod_atlas_id, HlodMaterialBytes, HlodMaterials, NoHlodMaterials, HLOD_ATLAS_PADDING_PX,
    HLOD_ATLAS_PX_MAX,
};
pub use hlod_cache::{
    rebuild_reasons, HlodCook, HlodCookRecord, HlodCooker, HlodRebuild, HlodStepRecord,
    RebuildReason, HLOD_STEP_NAME, HLOD_STEP_VERSION,
};
pub use instances::{
    check_instances, InstanceCheck, InstanceDesc, InstanceError, InstanceListBuilder,
    InstanceOverride, LevelBuilder,
};
pub use lights::{
    build_static_lighting, static_lighting_asset_id, StaticLightingBuild, StaticLightingPayload,
};
pub use manifest::{InteriorDesc, ManifestBuilder, ManifestError, PortalDesc, PORTAL_SLACK_M};
pub use material_colour::{bake_colour, BakeColour};
pub use regions::physics_region_size_m;
pub use statics::{
    build_interior_static_meshes, build_static_meshes, interior_static_meshes_asset_id,
    static_meshes_asset_id, InteriorStaticBuild, InteriorStaticMesh, InteriorStaticPayload,
    StaticMeshBuild, StaticMeshError, StaticMeshObject, StaticMeshPayload,
};
pub use world_command::{
    cook_world_hlod, manifest_name, placed_world, PlacedMesh, PlacedWorld, WorldHlodReport,
    BAKE_MATERIAL_EXTENSION, HLOD_RECORD_DIR,
};

use euc_math::DAabb;
use euc_world::{CellId, GridDesc};

/// One placed object as the cook sees it for cell assignment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PlacedBounds {
    /// The object's persistent identity (`EntityGuid`'s value).
    pub guid: u64,
    /// The object's bounds grown by the distance it must be visible from.
    pub streaming_bounds: DAabb,
}

/// The objects of one cell.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CellObjects {
    pub cell: CellId,
    /// Guids of the cell's objects, ascending.
    pub guids: Vec<u64>,
}

/// Result of [`assign_objects`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct CellAssignments {
    /// Every cell that has an object, in manifest order ([`CellId::morton_key`]).
    pub cells: Vec<CellObjects>,
    /// Guids of the objects no cell can hold (larger than a top-level cell, or centred outside
    /// the world), ascending. They are still in `cells`, in the nearest
    /// top-level cell, so nothing is dropped; the cook reports them.
    pub uncontained: Vec<u64>,
}

/// Sorts placed objects into cells: each object into exactly one cell
/// ([`GridDesc::assign`]). The result does not depend on the order of `objects`.
pub fn assign_objects(grid: &GridDesc, objects: &[PlacedBounds]) -> CellAssignments {
    let mut placed: Vec<(u64, u64, CellId)> = Vec::with_capacity(objects.len());
    let mut uncontained = Vec::new();
    for object in objects {
        let got = grid.assign(object.streaming_bounds);
        if !got.contained {
            uncontained.push(object.guid);
        }
        placed.push((got.cell.morton_key(), object.guid, got.cell));
    }
    placed.sort_unstable_by_key(|&(key, guid, _)| (key, guid));
    uncontained.sort_unstable();
    let mut cells: Vec<CellObjects> = Vec::new();
    for (_, guid, cell) in placed {
        match cells.last_mut() {
            Some(last) if last.cell == cell => last.guids.push(guid),
            _ => cells.push(CellObjects {
                cell,
                guids: vec![guid],
            }),
        }
    }
    CellAssignments { cells, uncontained }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{DVec3, WorldPos};

    fn object(guid: u64, centre: [f64; 2], half: f64) -> PlacedBounds {
        PlacedBounds {
            guid,
            streaming_bounds: DAabb::from_center_half_extents(
                WorldPos(DVec3::new(centre[0], 0.0, centre[1])),
                DVec3::new(half, 5.0, half),
            ),
        }
    }

    fn sample() -> Vec<PlacedBounds> {
        vec![
            object(40, [10.0, 10.0], 2.0),
            object(7, [20.0, 30.0], 1.0),
            object(9, [-500.0, 900.0], 100.0),
            object(3, [0.0, 0.0], 40_000.0),
            object(12, [300.0, 10.0], 2.0),
            object(1, [10.0, 300.0], 2.0),
        ]
    }

    #[test]
    fn objects_group_by_cell_in_manifest_order() {
        let grid = GridDesc::default();
        let got = assign_objects(&grid, &sample());
        let listed: Vec<(String, Vec<u64>)> = got
            .cells
            .iter()
            .map(|c| (c.cell.to_string(), c.guids.clone()))
            .collect();
        assert_eq!(
            listed,
            [
                ("L0:512,512".to_string(), vec![7, 40]),
                ("L0:514,512".to_string(), vec![12]),
                ("L0:512,514".to_string(), vec![1]),
                ("L1:254,259".to_string(), vec![9]),
                ("L7:4,4".to_string(), vec![3]),
            ]
        );
        assert_eq!(got.uncontained, [3]);
        let keys: Vec<u64> = got.cells.iter().map(|c| c.cell.morton_key()).collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn the_result_does_not_depend_on_input_order() {
        let grid = GridDesc::default();
        let objects = sample();
        let expected = assign_objects(&grid, &objects);
        let mut reversed = objects.clone();
        reversed.reverse();
        assert_eq!(assign_objects(&grid, &reversed), expected);
        let mut rotated = objects;
        rotated.rotate_left(2);
        assert_eq!(assign_objects(&grid, &rotated), expected);
        assert_eq!(assign_objects(&grid, &[]), CellAssignments::default());
    }
}
