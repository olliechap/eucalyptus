//! The world cook's static colliders (PHYS-06c): [`build_static_colliders`] turns a world's
//! placed colliders into one `static_colliders` payload (`MPSB`, physics' static batch) for each
//! cell and data layer that has any, and [`StaticColliderBuild::add_to_manifest`] lists them in
//! the world manifest. Clients and servers load them through `euc_world_physics`.
//!
//! Each collider goes in the cell its object is assigned to and must lie in the cell's loose
//! bounds. Physics lets a region's colliders hang only so far over its edge: a triangle mesh
//! that reaches further is cut there, and any other shape that does is refused (PHYS-61). The
//! bytes depend on the colliders and the region size, and never on the order the colliders
//! arrive in: a payload lists them by guid and holds each cooked shape once.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_physics_format::{
    check_hulls, check_triangles, decode, encode, encode_static_batch, read_header, ConvexHull,
    CookedShape, DecodeLimits, FormatError, PartShape, StaticBatchData, StaticBatchPart,
    MAX_REGION_SIZE_M, SEAM_MARGIN_M,
};
use euc_world::{
    payload_kind_hash, CellId, DataLayerId, GridDesc, PayloadRecord, STATIC_COLLIDERS_KIND,
};

use crate::regions::Regions;
use crate::ManifestBuilder;

/// How far a rotation's length may be from 1, as for a static mesh.
const ROTATION_TOLERANCE: f32 = 1.0e-3;

/// A collider's shape.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ColliderShape<'a> {
    Ball(f32),
    /// Half extents.
    Cuboid(Vec3),
    /// Along the collider's y axis.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    /// Along the collider's y axis.
    Cylinder {
        half_height: f32,
        radius: f32,
    },
    /// A cooked shape's `.mphys` bytes. Physics has no scale, so one with an object's scale in
    /// it is a shape of its own: [`scale_cooked_shape`].
    Cooked(&'a [u8]),
}

/// One static collider of a world, as the world cook reads it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StaticColliderObject<'a> {
    /// The object's persistent identity (`EntityGuid`'s value). Unique in the world.
    pub guid: u64,
    /// The cell the object is assigned to ([`crate::assign_objects`]).
    pub cell: CellId,
    /// The data layer the object belongs to, or `None` for base content.
    pub layer: Option<DataLayerId>,
    pub shape: ColliderShape<'a>,
    pub position: WorldPos,
    pub rotation: Quat,
    /// The physics material's id.
    pub material: u16,
    /// The collision layer, 0 to 63.
    pub collision_layer: u8,
    /// What a query's hit reports as its user tag.
    pub user_tag: u32,
}

/// One cooked `static_colliders` payload.
#[derive(Clone, PartialEq, Debug)]
pub struct StaticColliderPayload {
    pub cell: CellId,
    pub layer: Option<DataLayerId>,
    /// A sub-asset of the world: [`static_colliders_asset_id`].
    pub asset: AssetId,
    /// The encoded static batch.
    pub bytes: Vec<u8>,
    pub colliders: usize,
}

/// Result of [`build_static_colliders`].
#[derive(Clone, PartialEq, Debug, Default)]
pub struct StaticColliderBuild {
    /// One payload per cell and layer with colliders: by cell in manifest order
    /// ([`CellId::morton_key`]), base content before its layers, layers ascending.
    pub payloads: Vec<StaticColliderPayload>,
}

/// Why a world's static colliders cannot be cooked.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum StaticColliderError {
    #[error(
        "physics regions of {region_size_m} m (`physics.region_size_m`) do not fit the world's \
         {leaf_size_m} m cells: they must be a whole number of cells, and at most \
         {MAX_REGION_SIZE_M} m"
    )]
    Regions {
        region_size_m: f64,
        leaf_size_m: f64,
    },
    #[error("object {guid}: cell {cell} is not in the world's grid")]
    CellOutsideGrid { guid: u64, cell: CellId },
    #[error("object {guid}: its collider is outside the loose bounds of its cell {cell}")]
    OutsideCell { guid: u64, cell: CellId },
    #[error("object {0} has two colliders")]
    DuplicateGuid(u64),
    #[error("object {guid}: its collider {reason}")]
    Collider { guid: u64, reason: String },
    #[error("cell {cell}: {source}")]
    Payload { cell: CellId, source: FormatError },
}

/// The asset id of a cell's `static_colliders` payload: a sub-asset of `world`,
/// `static_colliders/<cell>` for base content and `static_colliders/<cell>/layer/<id>` for a
/// layer.
pub fn static_colliders_asset_id(
    world: AssetId,
    cell: CellId,
    layer: Option<DataLayerId>,
) -> AssetId {
    let name = match layer {
        None => format!("static_colliders/{cell}"),
        Some(layer) => format!("static_colliders/{cell}/layer/{}", layer.0),
    };
    AssetId::derive(world, &name)
}

/// Cooks the `static_colliders` payloads of the world `world` on `grid`, for a game whose
/// physics regions are `region_size_m` wide (`physics.region_size_m`).
pub fn build_static_colliders(
    grid: &GridDesc,
    region_size_m: f64,
    world: AssetId,
    objects: &[StaticColliderObject<'_>],
) -> Result<StaticColliderBuild, StaticColliderError> {
    if objects.is_empty() {
        return Ok(StaticColliderBuild::default());
    }
    let regions = Regions::new(grid, region_size_m).ok_or(StaticColliderError::Regions {
        region_size_m,
        leaf_size_m: grid.leaf_size_m,
    })?;
    let mut seen = BTreeSet::new();
    // Keyed by Morton key first, so the payloads come in manifest order.
    let mut sets: BTreeMap<(u64, CellId, Option<DataLayerId>), Vec<Placed<'_>>> = BTreeMap::new();
    for object in objects {
        let (guid, cell) = (object.guid, object.cell);
        if !seen.insert(guid) {
            return Err(StaticColliderError::DuplicateGuid(guid));
        }
        if !grid.contains_cell(cell) {
            return Err(StaticColliderError::CellOutsideGrid { guid, cell });
        }
        let bounds =
            bounds(object).map_err(|reason| StaticColliderError::Collider { guid, reason })?;
        if !cell.loose_bounds(grid).contains(bounds) {
            return Err(StaticColliderError::OutsideCell { guid, cell });
        }
        let pieces = pieces(object, &bounds, &regions)
            .map_err(|reason| StaticColliderError::Collider { guid, reason })?;
        sets.entry((cell.morton_key(), cell, object.layer))
            .or_default()
            .push(Placed { object, pieces });
    }
    let mut payloads = Vec::with_capacity(sets.len());
    for ((_, cell, layer), mut set) in sets {
        set.sort_by_key(|placed| placed.object.guid);
        payloads.push(StaticColliderPayload {
            cell,
            layer,
            asset: static_colliders_asset_id(world, cell, layer),
            bytes: encode_set(cell.bounds(grid).center(), &set)
                .map_err(|source| StaticColliderError::Payload { cell, source })?,
            colliders: set.len(),
        });
    }
    Ok(StaticColliderBuild { payloads })
}

/// A collider, and what it is cut into when it reaches too far past its physics region.
struct Placed<'a> {
    object: &'a StaticColliderObject<'a>,
    /// Cooked meshes at the object's position, turned already. Empty for a collider that is
    /// whole.
    pieces: Vec<Vec<u8>>,
}

/// The pieces of a collider that is too wide for the region its middle is in; none when it fits.
fn pieces(
    object: &StaticColliderObject<'_>,
    bounds: &DAabb,
    regions: &Regions,
) -> Result<Vec<Vec<u8>>, String> {
    if regions.hold(bounds) {
        return Ok(Vec::new());
    }
    let cut = match object.shape {
        ColliderShape::Cooked(bytes) => {
            let rotation = object.rotation.normalize_or_identity();
            regions.cut(bytes, object.position, rotation)?
        }
        _ => None,
    };
    cut.ok_or_else(|| {
        format!(
            "reaches more than {SEAM_MARGIN_M} m past the edge of the physics region its middle \
             is in, and only a triangle mesh can be cut there: move it, or make it of smaller \
             colliders or a triangle mesh"
        )
    })
}

/// The world bounds of a collider, or what is wrong with it.
fn bounds(object: &StaticColliderObject<'_>) -> Result<DAabb, String> {
    let q = object.rotation;
    let length = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if !(1.0 - ROTATION_TOLERANCE..=1.0 + ROTATION_TOLERANCE).contains(&length) {
        return Err("has a rotation that is not a unit quaternion".into());
    }
    // Physics takes a rotation this close to a unit one and normalises it.
    let q = q.normalize_or_identity();
    let p = object.position.0;
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err("has a position that is not finite".into());
    }
    if object.collision_layer > 63 {
        return Err(format!(
            "is on collision layer {}; the last is 63",
            object.collision_layer
        ));
    }
    let round = |half_height: f32, radius: f32, top: f32| {
        if !(half_height > 0.0 && radius > 0.0) {
            return Err("has a size that is not above zero".to_string());
        }
        Ok(Vec3::new(radius, half_height + top, radius))
    };
    let (centre, half) = match object.shape {
        ColliderShape::Ball(r) => (Vec3::ZERO, round(r, r, 0.0)?),
        ColliderShape::Cuboid(h) => {
            if !(h.x > 0.0 && h.y > 0.0 && h.z > 0.0) {
                return Err("has a size that is not above zero".into());
            }
            (Vec3::ZERO, h)
        }
        ColliderShape::Capsule {
            half_height,
            radius,
        } => (Vec3::ZERO, round(half_height, radius, radius)?),
        ColliderShape::Cylinder {
            half_height,
            radius,
        } => (Vec3::ZERO, round(half_height, radius, 0.0)?),
        ColliderShape::Cooked(bytes) => {
            let header = read_header(bytes).map_err(|err| format!("is not a shape: {err}"))?;
            let [min, max] = [header.aabb_min, header.aabb_max].map(|[x, y, z]| Vec3::new(x, y, z));
            ((min + max) * 0.5, (max - min) * 0.5)
        }
    };
    if !(half.x.is_finite() && half.y.is_finite() && half.z.is_finite()) {
        return Err("has a size that is not finite".into());
    }
    let (x, y, z) = (
        q.rotate(Vec3::new(half.x, 0.0, 0.0)),
        q.rotate(Vec3::new(0.0, half.y, 0.0)),
        q.rotate(Vec3::new(0.0, 0.0, half.z)),
    );
    let reach = |a: f32, b: f32, c: f32| f64::from(a.abs() + b.abs() + c.abs());
    Ok(DAabb::from_center_half_extents(
        object.position.offset(q.rotate(centre)),
        DVec3::new(
            reach(x.x, y.x, z.x),
            reach(x.y, y.y, z.y),
            reach(x.z, y.z, z.z),
        ),
    ))
}

/// The static batch of a set of colliders in guid order, measured from `origin`.
fn encode_set(origin: WorldPos, set: &[Placed<'_>]) -> Result<Vec<u8>, FormatError> {
    let mut data = StaticBatchData {
        origin: [origin.0.x, origin.0.y, origin.0.z],
        ..StaticBatchData::default()
    };
    // The encoder keeps each shape once by its content; this saves copying the same one again.
    let mut shapes: BTreeMap<&[u8], u32> = BTreeMap::new();
    let mut cooked = |data: &mut StaticBatchData, bytes| {
        PartShape::Cooked(*shapes.entry(bytes).or_insert_with_key(|bytes| {
            data.shapes.push(bytes.to_vec());
            data.shapes.len() as u32 - 1
        }))
    };
    for Placed { object, pieces } in set {
        let at = object.position.relative_to(origin);
        let part = |shape, q: Quat| StaticBatchPart {
            shape,
            translation: [at.x, at.y, at.z],
            rotation: [q.x, q.y, q.z, q.w],
            material: object.material,
            layer: object.collision_layer,
            user_tag: object.user_tag,
        };
        if !pieces.is_empty() {
            for piece in pieces {
                let shape = cooked(&mut data, piece.as_slice());
                data.parts.push(part(shape, Quat::IDENTITY));
            }
            continue;
        }
        let shape = match object.shape {
            ColliderShape::Ball(r) => PartShape::Ball(r),
            ColliderShape::Cuboid(h) => PartShape::Cuboid([h.x, h.y, h.z]),
            ColliderShape::Capsule {
                half_height,
                radius,
            } => PartShape::Capsule {
                half_height,
                radius,
            },
            ColliderShape::Cylinder {
                half_height,
                radius,
            } => PartShape::Cylinder {
                half_height,
                radius,
            },
            ColliderShape::Cooked(bytes) => cooked(&mut data, bytes),
        };
        data.parts.push(part(shape, object.rotation));
    }
    encode_static_batch(&data)
}

/// A cooked shape's `.mphys` with `scale` in its vertices: physics has no scale, so each scale
/// an object is placed with is a shape of its own. A negative scale mirrors it. One that makes a
/// hull or a triangle larger than physics takes is refused.
pub fn scale_cooked_shape(bytes: &[u8], scale: Vec3) -> Result<Vec<u8>, String> {
    let s = [scale.x, scale.y, scale.z];
    if s.iter().any(|v| !v.is_finite() || *v == 0.0) {
        return Err(format!("cannot be scaled by {scale:?}"));
    }
    if s == [1.0; 3] {
        return Ok(bytes.to_vec());
    }
    let (header, mut shape) =
        decode(bytes, &DecodeLimits::default()).map_err(|err| format!("is not a shape: {err}"))?;
    // An odd number of mirrored axes turns every triangle inside out: turn them back.
    let flip = s.iter().filter(|v| **v < 0.0).count() % 2 == 1;
    let grow = |points: &mut Vec<[f32; 3]>| {
        for p in points {
            *p = [p[0] * s[0], p[1] * s[1], p[2] * s[2]];
        }
    };
    let hull = |hull: &mut ConvexHull| {
        grow(&mut hull.vertices);
        if flip {
            hull.triangles.iter_mut().for_each(|t| t.swap(1, 2));
        }
    };
    match &mut shape {
        CookedShape::Convex(h) => hull(h),
        CookedShape::Compound(parts) => parts.iter_mut().for_each(hull),
        CookedShape::TriMesh(mesh) => {
            grow(&mut mesh.vertices);
            if flip {
                mesh.triangles.iter_mut().for_each(|t| t.swap(1, 2));
            }
        }
        CookedShape::HeightField(field) => {
            if s.iter().any(|v| *v < 0.0) {
                return Err("is a height field, which cannot be mirrored".into());
            }
            for (size, s) in field.scale.iter_mut().zip(s) {
                *size *= s;
            }
        }
    }
    let scaled = |err: String| format!("scaled by {scale:?}: {err}");
    check_hulls(&shape).map_err(|err| scaled(err.to_string()))?;
    check_triangles(&shape).map_err(|err| scaled(err.to_string()))?;
    encode(&shape, header.cook_fingerprint).map_err(|err| scaled(err.to_string()))
}

impl StaticColliderBuild {
    /// Lists every payload in the world manifest as its cell's `static_colliders` payload, in
    /// its layer. A payload holds its shapes, so it depends on no other asset.
    pub fn add_to_manifest(&self, manifest: &mut ManifestBuilder) {
        for payload in &self.payloads {
            let len = payload.bytes.len() as u32;
            manifest.add_payload(
                payload.cell,
                PayloadRecord {
                    kind: payload_kind_hash(STATIC_COLLIDERS_KIND),
                    layer: payload.layer,
                    asset: payload.asset,
                    level: 0,
                    stored_bytes: len,
                    raw_bytes: len,
                },
            );
        }
    }

    /// The payload of `cell` in `layer`.
    pub fn payload(
        &self,
        cell: CellId,
        layer: Option<DataLayerId>,
    ) -> Option<&StaticColliderPayload> {
        self.payloads
            .iter()
            .find(|p| p.cell == cell && p.layer == layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_physics_format::{decode_static_batch, TriMesh};

    fn grid() -> GridDesc {
        GridDesc::default()
    }

    /// A wedge: a hull no axis of which looks like another, so a mirrored one differs.
    fn wedge() -> CookedShape {
        CookedShape::Convex(ConvexHull {
            vertices: vec![
                [0.0, 0.0, 0.0],
                [3.0, 0.0, 0.0],
                [0.0, 2.0, 0.0],
                [0.0, 0.0, 1.0],
            ],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        })
    }

    fn cooked(shape: &CookedShape) -> Vec<u8> {
        encode(shape, [7; 16]).unwrap()
    }

    fn object(
        guid: u64,
        cell: CellId,
        x: f64,
        layer: Option<DataLayerId>,
        shape: ColliderShape<'_>,
    ) -> StaticColliderObject<'_> {
        let middle = cell.bounds(&grid()).center().0;
        StaticColliderObject {
            guid,
            cell,
            layer,
            shape,
            position: WorldPos(DVec3::new(middle.x + x, 2.0, middle.z)),
            rotation: Quat::IDENTITY,
            material: 3,
            collision_layer: 5,
            user_tag: guid as u32 * 10,
        }
    }

    #[test]
    fn one_payload_per_cell_and_layer_whatever_the_order() {
        let world = AssetId(0xE0);
        let a = CellId::new(0, 512, 512, 0).unwrap();
        let b = CellId::new(0, 513, 512, 0).unwrap();
        let night = Some(DataLayerId(3));
        // The same shape in two places, as two copies of its bytes, and a primitive.
        let (one, two) = (cooked(&wedge()), cooked(&wedge()));
        let objects = [
            object(4, b, 30.0, None, ColliderShape::Ball(0.5)),
            object(1, a, 10.0, None, ColliderShape::Cooked(&one)),
            object(3, a, 20.0, night, ColliderShape::Cooked(&one)),
            object(2, a, 40.0, None, ColliderShape::Cooked(&two)),
        ];
        let build = build_static_colliders(&grid(), 2_048.0, world, &objects).unwrap();
        let sets: Vec<_> = build
            .payloads
            .iter()
            .map(|p| (p.cell, p.layer, p.colliders))
            .collect();
        assert_eq!(sets, [(a, None, 2), (a, night, 1), (b, None, 1)]);
        let mut reversed = objects;
        reversed.reverse();
        assert_eq!(
            build_static_colliders(&grid(), 2_048.0, world, &reversed).unwrap(),
            build
        );
        let base = decode_static_batch(&build.payload(a, None).unwrap().bytes).unwrap();
        let middle = a.bounds(&grid()).center().0;
        assert_eq!(base.origin, [middle.x, middle.y, middle.z]);
        assert_eq!(base.shapes, std::slice::from_ref(&one), "each shape once");
        let parts: Vec<_> = base
            .parts
            .iter()
            .map(|p| (p.translation, p.material, p.layer, p.user_tag))
            .collect();
        let part = |x, tag| ([x, 2.0, 0.0], 3, 5, tag);
        assert_eq!(parts, [part(10.0, 10), part(40.0, 20)], "by guid");
        assert_ne!(
            build.payload(a, None).unwrap().asset,
            build.payload(a, night).unwrap().asset
        );
    }

    #[test]
    fn a_collider_outside_its_cell_or_a_bad_one_is_refused() {
        let a = CellId::new(0, 512, 512, 0).unwrap();
        let ball = ColliderShape::Ball(1.0);
        let build = |objects: &[StaticColliderObject<'_>]| {
            build_static_colliders(&grid(), 2_048.0, AssetId(1), objects)
        };
        // The loose bounds end 128 m from the middle, and all of the collider is inside them.
        assert!(build(&[object(1, a, 127.0, None, ball)]).is_ok());
        assert_eq!(
            build(&[object(1, a, 127.5, None, ball)]),
            Err(StaticColliderError::OutsideCell { guid: 1, cell: a })
        );
        assert_eq!(
            build(&[object(5, a, 1.0, None, ball), object(5, a, 2.0, None, ball)]),
            Err(StaticColliderError::DuplicateGuid(5))
        );
        // A cooked shape and a turned box are measured where they are.
        let bytes = cooked(&wedge());
        let wedge = ColliderShape::Cooked(&bytes);
        assert!(build(&[object(1, a, 125.0, None, wedge)]).is_ok());
        assert!(build(&[object(1, a, 125.5, None, wedge)]).is_err());
        let plank = ColliderShape::Cuboid(Vec3::new(10.0, 1.0, 1.0));
        let mut turned = object(1, a, 120.0, None, plank);
        assert!(build(&[turned]).is_err());
        let half = std::f32::consts::FRAC_1_SQRT_2;
        turned.rotation = Quat {
            x: 0.0,
            y: half,
            z: 0.0,
            w: half,
        };
        assert!(build(&[turned]).is_ok());

        let mut slack = object(2, a, 0.0, None, ball);
        slack.rotation.w = 0.5;
        let mut nowhere = object(2, a, 0.0, None, ball);
        nowhere.position.0.y = f64::NAN;
        let mut layer = object(2, a, 0.0, None, ball);
        layer.collision_layer = 64;
        for (bad, why) in [
            (slack, "unit quaternion"),
            (nowhere, "not finite"),
            (layer, "layer 64"),
            (
                object(2, a, 0.0, None, ColliderShape::Ball(0.0)),
                "above zero",
            ),
            (
                object(2, a, 0.0, None, ColliderShape::Ball(f32::NAN)),
                "above zero",
            ),
            (
                object(2, a, 0.0, None, ColliderShape::Cooked(b"junk")),
                "not a shape",
            ),
        ] {
            let err = build(&[bad]).unwrap_err().to_string();
            assert!(err.starts_with("object 2") && err.contains(why), "{err}");
        }
    }

    #[test]
    fn a_shape_too_wide_for_its_region_is_cut_or_refused() {
        // A cell of 1,024 m, its middle on a corner of the 512 m regions.
        let cell = CellId::new(3, 64, 64, 0).unwrap();
        let build = |object| build_static_colliders(&grid(), 512.0, AssetId(1), &[object]);
        let plate = |half: f32| {
            let mut plate = object(
                8,
                cell,
                0.0,
                None,
                ColliderShape::Cuboid(Vec3::new(half, 1.0, half)),
            );
            plate.position.0.y = cell.bounds(&grid()).center().0.y;
            plate
        };
        assert!(build(plate(63.9)).is_ok());
        let err = build(plate(64.0)).unwrap_err().to_string();
        assert!(
            err.starts_with("object 8: its collider reaches more than 64 m"),
            "{err}"
        );
        let mesh = |half: f32| {
            cooked(&CookedShape::TriMesh(TriMesh {
                vertices: vec![
                    [-half, 0.0, -half],
                    [-half, 0.0, half],
                    [half, 0.0, half],
                    [half, 0.0, -half],
                ],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
                materials: None,
            }))
        };
        let (small, wide) = (mesh(60.0), mesh(150.0));
        for (bytes, parts) in [(&small, 1), (&wide, 4)] {
            let ground = StaticColliderObject {
                shape: ColliderShape::Cooked(bytes),
                ..plate(1.0)
            };
            let built = build(ground).unwrap();
            assert_eq!(built.payloads[0].colliders, 1);
            let batch = decode_static_batch(&built.payloads[0].bytes).unwrap();
            assert_eq!((batch.parts.len(), batch.shapes.len()), (parts, parts));
            assert!(batch.parts.iter().all(|p| p.user_tag == 80));
        }
        // Regions that are not whole cells matter only once something collides.
        let regions = |objects: &[StaticColliderObject<'_>]| {
            build_static_colliders(&grid(), 500.0, AssetId(1), objects)
        };
        assert!(regions(&[]).unwrap().payloads.is_empty());
        let err = regions(&[plate(1.0)]).unwrap_err().to_string();
        assert!(err.contains("regions of 500 m"), "{err}");
    }

    /// Six times the volume a closed surface encloses: negative when it is inside out.
    fn volume(points: &[[f32; 3]], triangles: &[[u32; 3]]) -> f32 {
        triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| {
                    let [x, y, z] = points[i as usize];
                    Vec3::new(x, y, z)
                });
                a.dot(b.cross(c))
            })
            .sum()
    }

    #[test]
    fn a_scaled_shape_keeps_its_outside_out() {
        let hull = cooked(&wedge());
        assert_eq!(scale_cooked_shape(&hull, Vec3::ONE).unwrap(), hull);
        let CookedShape::Convex(as_hull) = wedge() else {
            unreachable!()
        };
        let mesh = cooked(&CookedShape::TriMesh(TriMesh {
            vertices: as_hull.vertices.clone(),
            triangles: as_hull.triangles.iter().map(|t| t.map(u32::from)).collect(),
            materials: None,
        }));
        for scale in [
            Vec3::new(2.0, 1.0, 0.5),
            Vec3::new(-2.0, 1.0, 0.5),
            Vec3::new(-2.0, -1.0, 0.5),
            Vec3::new(-2.0, -1.0, -0.5),
        ] {
            let read = |bytes: &[u8]| {
                let bytes = scale_cooked_shape(bytes, scale).unwrap();
                decode(&bytes, &DecodeLimits::default()).unwrap()
            };
            // Six cubic metres before, and scaled by 2 x 1 x 0.5: the same after.
            let (header, CookedShape::Convex(h)) = read(&hull) else {
                panic!("a hull stays one")
            };
            let triangles: Vec<_> = h.triangles.iter().map(|t| t.map(u32::from)).collect();
            assert_eq!(volume(&h.vertices, &triangles), 6.0, "{scale:?}");
            assert_eq!(header.cook_fingerprint, [7; 16]);
            let far = [3.0 * scale.x, 2.0 * scale.y, scale.z];
            for (axis, far) in far.into_iter().enumerate() {
                assert_eq!(
                    (header.aabb_min[axis], header.aabb_max[axis]),
                    (far.min(0.0), far.max(0.0))
                );
            }
            let (_, CookedShape::TriMesh(m)) = read(&mesh) else {
                panic!("a mesh stays one")
            };
            assert_eq!(volume(&m.vertices, &m.triangles), 6.0, "{scale:?}");
        }
        // The last makes the hull 24 m wide, over physics' 20 m.
        for bad in [
            Vec3::new(0.0, 1.0, 1.0),
            Vec3::new(1.0, f32::NAN, 1.0),
            Vec3::new(8.0, 1.0, 1.0),
        ] {
            assert!(scale_cooked_shape(&hull, bad).is_err());
        }
    }
}
