//! Level instances (WPART-11): a sub-level placed many times, cooked once.
//!
//! A **level** is a cooked payload (`MLVL`) holding a sub-level's entities in its own local
//! space, as a cell entity payload, plus the level instances placed inside it. A **level
//! instance** places a level in a cell (or inside another level) with a transform and a list
//! of overrides. The cook writes each level once, under one asset id, and every cell that
//! holds an instance of it lists that asset among its payloads; a cell's own instances are in
//! its instance list payload (`MLIN`). So 3,000 near-identical buildings cost one cooked
//! payload and 3,000 records of about 72 bytes.
//!
//! ```text
//! MLIN  header 16 B  magic "MLIN", version u16, 2 zero bytes, instance_count u32, 4 zero bytes
//!       instances    instance_count × record                         ascending by guid
//! MLVL  header 24 B  magic "MLVL", version u16, 2 zero bytes, entities_len u32,
//!                    instance_count u32, 8 zero bytes
//!       entities     entities_len bytes: a cell entity payload (MCEL), local guids
//!       instances    instance_count × record                         ascending by guid
//! record  72 B       guid u64, level asset u128, position 3 × f64, rotation 4 × f32 (x y z w),
//!                    scale f32, override_count u16, 2 zero bytes
//!         overrides  override_count × (path_len u8, path_len × u64, type_len u16, UTF-8
//!                    component path, patch_len u32, reflection binary of a patch value)
//!                                                    ascending by (path, component path)
//! ```
//!
//! Little-endian; one valid encoding of a given content, like the manifest.
//!
//! # Guids
//!
//! Entities of an instance never use the sub-level's own guids, which every other instance
//! of it shares. An entity gets `EntityGuid::derive(instance guid, local guid)`, and an
//! instance nested in a level gets `derive(outer instance guid, its local guid)` before its
//! own entities derive from that: the derivation is applied again at each level of nesting
//! (module spec, Level instances, Resolution). An instance placed directly in a cell uses its
//! record's guid as it is: it is a placed object like any other.
//!
//! # Overrides
//!
//! An override names an entity by a path of local guids (the nested instances to go through,
//! then the entity), a component by its path, and carries a `euc_reflect` patch applied to
//! that component's value when the entity is spawned. An outer instance's override is applied
//! after an inner one's, so the placement nearest the world wins.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{Component, EntityGuid};
use euc_math::{DVec3, Quat, WorldPos};
use euc_reflect::{Patch, Value};

use crate::entities::EntityPayload;
use crate::WorldError;

/// The payload kind name of a cell's instance list; the manifest stores its hash.
pub const INSTANCES_KIND: &str = "instances";
/// The payload kind name of a cooked level; the manifest stores its hash.
pub const LEVEL_KIND: &str = "level";
/// The first four bytes of an instance list.
pub const INSTANCE_LIST_MAGIC: [u8; 4] = *b"MLIN";
/// The first four bytes of a cooked level.
pub const LEVEL_MAGIC: [u8; 4] = *b"MLVL";
/// The version of both formats this build reads and the cook writes.
pub const INSTANCE_FORMAT_VERSION: u16 = 1;
/// How deep level instances may nest: an instance in a cell is depth 1.
pub const MAX_INSTANCE_DEPTH: u8 = 4;
/// Most instances one cell (or one layer of it) may expand to, nested ones included.
pub const MAX_EXPANDED_INSTANCES: usize = 65_536;
/// Most overrides one cell (or one layer of it) may expand to, nested ones included. An
/// instance repeats its level's overrides each time the level is placed, so the count, not
/// the bytes, is what grows; four for each of [`MAX_EXPANDED_INSTANCES`].
pub const MAX_EXPANDED_OVERRIDES: usize = 4 * MAX_EXPANDED_INSTANCES;

/// The guid of something inside a level instance: `EntityGuid::derive(instance, local)` on
/// plain numbers, for the cook, which checks the guids a world will hold without linking the
/// ECS. Apply it once per level of nesting, outermost first.
pub fn derive_instance_guid(instance: u64, local: u64) -> u64 {
    EntityGuid::derive(EntityGuid(instance), EntityGuid(local)).0
}

/// Byte sizes of the instance formats, shared with the cook's writer.
pub mod instance_layout {
    pub const LIST_HEADER_LEN: usize = 16;
    pub const LEVEL_HEADER_LEN: usize = 24;
    pub const RECORD_LEN: usize = 72;
}

use instance_layout::*;

/// Where an instance puts its level: a position in the world, a rotation and a uniform scale.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InstanceTransform {
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: f32,
}

impl Default for InstanceTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

fn quat_mul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

fn quat_normalised(q: Quat) -> Quat {
    let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if n > 0.0 && n.is_finite() {
        Quat {
            x: q.x / n,
            y: q.y / n,
            z: q.z / n,
            w: q.w / n,
        }
    } else {
        Quat::IDENTITY
    }
}

impl InstanceTransform {
    pub const IDENTITY: Self = Self {
        position: WorldPos::ORIGIN,
        rotation: Quat::IDENTITY,
        scale: 1.0,
    };

    /// A placement at `position` with no rotation or scale.
    pub fn at(position: WorldPos) -> Self {
        Self {
            position,
            ..Self::IDENTITY
        }
    }

    /// A direction or offset of the level in the world: scaled and rotated, not moved. In
    /// `f64`, so a level placed far from the origin keeps its precision.
    pub fn vector(&self, local: DVec3) -> DVec3 {
        let (qx, qy, qz, qw) = (
            f64::from(self.rotation.x),
            f64::from(self.rotation.y),
            f64::from(self.rotation.z),
            f64::from(self.rotation.w),
        );
        let s = f64::from(self.scale);
        let (vx, vy, vz) = (local.x * s, local.y * s, local.z * s);
        // v + 2 w (q × v) + 2 q × (q × v)
        let (tx, ty, tz) = (
            2.0 * (qy * vz - qz * vy),
            2.0 * (qz * vx - qx * vz),
            2.0 * (qx * vy - qy * vx),
        );
        DVec3::new(
            vx + qw * tx + (qy * tz - qz * ty),
            vy + qw * ty + (qz * tx - qx * tz),
            vz + qw * tz + (qx * ty - qy * tx),
        )
    }

    /// A point of the level in the world.
    pub fn point(&self, local: DVec3) -> WorldPos {
        let v = self.vector(local);
        WorldPos(DVec3::new(
            self.position.0.x + v.x,
            self.position.0.y + v.y,
            self.position.0.z + v.z,
        ))
    }

    /// An orientation of the level in the world.
    pub fn orientation(&self, local: Quat) -> Quat {
        quat_normalised(quat_mul(self.rotation, local))
    }

    /// A length of the level in the world.
    pub fn length(&self, local: f32) -> f32 {
        local * self.scale
    }

    /// The transform of something placed at `inner` inside a level placed at `self`.
    pub fn then(&self, inner: &InstanceTransform) -> InstanceTransform {
        InstanceTransform {
            position: self.point(inner.position.0),
            rotation: self.orientation(inner.rotation),
            scale: self.scale * inner.scale,
        }
    }

    /// Why no instance can use this transform, if so.
    fn problem(&self) -> Option<&'static str> {
        let p = self.position.0;
        let q = self.rotation;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Some("a position that is not finite");
        }
        let n = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
        if !n.is_finite() || (n - 1.0).abs() > 1e-3 {
            return Some("a rotation that is not a unit quaternion");
        }
        if !(self.scale.is_finite() && self.scale > 0.0) {
            return Some("a scale that is not above 0");
        }
        None
    }
}

/// Marks the entity that stands for one placed level instance. It is spawned with the
/// instance, before the instance's entities, and holds the instance's guid: the record's own
/// for an instance placed in a cell, a derived one for a nested instance.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LevelInstance {
    /// The cooked level this is an instance of.
    pub level: AssetId,
    /// Where the level is in the world, with every enclosing instance's transform applied.
    pub transform: InstanceTransform,
    /// 1 for an instance placed in a cell, up to [`MAX_INSTANCE_DEPTH`] for nested ones.
    pub depth: u8,
    /// The instance this one is nested in.
    pub parent: Option<EntityGuid>,
}

impl Component for LevelInstance {}

/// Rewrites one component's value for an instance's transform: what turns a position
/// authored in the level's local space into one in the world. `euc_world` names no component
/// type (module invariant 7), so whoever owns a component that holds a position, a rotation
/// or a size registers a placer for its path with `Activation::register_instance_placer`.
/// A component with no placer is spawned as authored.
pub trait InstancePlacer: Send + Sync + 'static {
    /// Changes `value`, the component as the level's payload holds it, for `transform`. An
    /// error fails the cell, with the text as the reason.
    fn place(&self, value: &mut Value, transform: &InstanceTransform) -> Result<(), String>;
}

impl<F> InstancePlacer for F
where
    F: Fn(&mut Value, &InstanceTransform) -> Result<(), String> + Send + Sync + 'static,
{
    fn place(&self, value: &mut Value, transform: &InstanceTransform) -> Result<(), String> {
        self(value, transform)
    }
}

/// One override of an instance record, as stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InstanceOverrideRef<'a> {
    /// Local guids: the nested instances to go through, then the entity. One to
    /// [`MAX_INSTANCE_DEPTH`] long.
    path: &'a [u8],
    /// The overridden component's registered path.
    pub type_path: &'a str,
    /// `euc_reflect::to_binary` of the patch's value form.
    pub patch: &'a [u8],
}

impl<'a> InstanceOverrideRef<'a> {
    /// The local guids of the path.
    pub fn path(&self) -> impl ExactSizeIterator<Item = u64> + 'a {
        self.path
            .as_chunks::<8>()
            .0
            .iter()
            .map(|chunk| u64::from_le_bytes(*chunk))
    }
}

/// One instance record of a list or a level.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InstanceRecord<'a> {
    /// The instance's guid: unique in the world for a cell's list, local to its level for a
    /// level's.
    pub guid: u64,
    pub level: AssetId,
    pub transform: InstanceTransform,
    override_count: u16,
    /// The bytes of the overrides, checked by the parser.
    overrides: &'a [u8],
}

impl<'a> InstanceRecord<'a> {
    pub fn override_count(&self) -> usize {
        usize::from(self.override_count)
    }

    /// The record's overrides, ascending by path then component path.
    pub fn overrides(&self) -> impl Iterator<Item = InstanceOverrideRef<'a>> + 'a {
        let bytes = self.overrides;
        let mut at = 0usize;
        (0..self.override_count).filter_map(move |_| {
            // The parser bounded all of this; a miss ends the walk instead of panicking.
            let path_len = usize::from(*bytes.get(at)?);
            let path = bytes.get(at + 1..at + 1 + path_len * 8)?;
            at += 1 + path_len * 8;
            let type_len = usize::from(u16_at(bytes, at)?);
            let type_path = std::str::from_utf8(bytes.get(at + 2..at + 2 + type_len)?).ok()?;
            at += 2 + type_len;
            let patch_len = u32_at(bytes, at)? as usize;
            let patch = bytes.get(at + 4..at + 4 + patch_len)?;
            at += 4 + patch_len;
            Some(InstanceOverrideRef {
                path,
                type_path,
                patch,
            })
        })
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

fn f64_at(b: &[u8], at: usize) -> Option<f64> {
    u64_at(b, at).map(f64::from_bits)
}

/// Checks `count` records starting at `at` and returns their offsets and the end.
fn parse_records(bytes: &[u8], mut at: usize, count: usize) -> Result<(Vec<u32>, usize), String> {
    let bad = |why: &str| Err(why.to_string());
    // Every record needs its fixed part, so a count the bytes cannot hold is refused before
    // anything is allocated for it.
    if count.saturating_mul(RECORD_LEN) > bytes.len().saturating_sub(at) {
        return bad("the instance count does not fit the bytes");
    }
    let mut offsets = Vec::with_capacity(count);
    let mut last_guid = 0u64;
    for _ in 0..count {
        let Ok(offset) = u32::try_from(at) else {
            return bad("the payload is larger than 4 GiB");
        };
        offsets.push(offset);
        let Some(record) = record_at(bytes, at) else {
            return bad("an instance record is cut short");
        };
        if record.guid <= last_guid {
            return bad("the instances are out of order, or a guid is 0");
        }
        last_guid = record.guid;
        if record.level == AssetId::NONE {
            return bad("an instance has no level asset");
        }
        if let Some(problem) = record.transform.problem() {
            return Err(format!("instance {:016x} has {problem}", record.guid));
        }
        if bytes.get(at + 70..at + 72) != Some(&[0, 0]) {
            return bad("record padding is not zero");
        }
        at += RECORD_LEN;
        // Overrides: structure, order and readable patches.
        let mut last: Option<(&[u8], &str)> = None;
        for _ in 0..record.override_count {
            let Some(path_len) = bytes.get(at).map(|len| usize::from(*len)) else {
                return bad("an override is cut short");
            };
            if path_len == 0 || path_len > usize::from(MAX_INSTANCE_DEPTH) {
                return bad("an override's path is empty or too long");
            }
            let Some(path) = bytes.get(at + 1..at + 1 + path_len * 8) else {
                return bad("an override is cut short");
            };
            if path.as_chunks::<8>().0.contains(&[0; 8]) {
                return bad("an override's path has a guid of 0");
            }
            at += 1 + path_len * 8;
            let Some(type_len) = u16_at(bytes, at).map(usize::from) else {
                return bad("an override is cut short");
            };
            let Some(raw) = bytes.get(at + 2..at + 2 + type_len) else {
                return bad("an override is cut short");
            };
            let Ok(type_path) = std::str::from_utf8(raw) else {
                return bad("an override's component path is not UTF-8");
            };
            if type_path.is_empty() {
                return bad("an override has no component path");
            }
            at += 2 + type_len;
            let Some(patch_len) = u32_at(bytes, at).map(|len| len as usize) else {
                return bad("an override is cut short");
            };
            let Some(patch) = bytes.get(at + 4..).and_then(|rest| rest.get(..patch_len)) else {
                return bad("an override's patch is cut short");
            };
            at += 4 + patch_len;
            let readable = euc_reflect::from_binary(patch)
                .ok()
                .and_then(|value| Patch::from_value(&value).ok());
            if readable.is_none() {
                return Err(format!(
                    "an override of `{type_path}` in instance {:016x} is not a patch",
                    record.guid
                ));
            }
            // Compared as guid lists, which is what the cook sorts by.
            let key = |path: &[u8]| -> Vec<u64> {
                path.as_chunks::<8>()
                    .0
                    .iter()
                    .map(|chunk| u64::from_le_bytes(*chunk))
                    .collect()
            };
            if let Some((last_path, last_type)) = last
                && (key(last_path), last_type) >= (key(path), type_path)
            {
                return bad("an instance's overrides are out of order");
            }
            last = Some((path, type_path));
        }
    }
    Ok((offsets, at))
}

/// Reads the fixed part of a record and finds its overrides, unchecked beyond their bounds.
fn record_at(bytes: &[u8], at: usize) -> Option<InstanceRecord<'_>> {
    let fixed = bytes.get(at..at + RECORD_LEN)?;
    let guid = u64_at(fixed, 0)?;
    let level = AssetId(u128::from_le_bytes(fixed.get(8..24)?.try_into().ok()?));
    let transform = InstanceTransform {
        position: WorldPos(DVec3::new(
            f64_at(fixed, 24)?,
            f64_at(fixed, 32)?,
            f64_at(fixed, 40)?,
        )),
        rotation: Quat {
            x: f32_at(fixed, 48)?,
            y: f32_at(fixed, 52)?,
            z: f32_at(fixed, 56)?,
            w: f32_at(fixed, 60)?,
        },
        scale: f32_at(fixed, 64)?,
    };
    let override_count = u16_at(fixed, 68)?;
    Some(InstanceRecord {
        guid,
        level,
        transform,
        override_count,
        overrides: bytes.get(at + RECORD_LEN..)?,
    })
}

/// A checked list of instance records over its bytes: a cell's (`MLIN`) or a level's.
#[derive(Clone, Debug)]
pub struct InstanceList<'a> {
    bytes: &'a [u8],
    /// Byte offset of each record.
    records: Vec<u32>,
}

impl<'a> InstanceList<'a> {
    /// Checks the bytes of a cell's instance list and wraps them.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        let bad = |why: &str| Err(why.to_string());
        if bytes.len() < LIST_HEADER_LEN {
            return bad("shorter than the header");
        }
        if bytes[..4] != INSTANCE_LIST_MAGIC {
            return bad("the magic is not MLIN");
        }
        let version = u16_at(bytes, 4).unwrap_or(0);
        if version != INSTANCE_FORMAT_VERSION {
            return Err(format!(
                "version {version}, and this build reads version {INSTANCE_FORMAT_VERSION}"
            ));
        }
        if bytes[6..8] != [0; 2] || bytes[12..16] != [0; 4] {
            return bad("header padding is not zero");
        }
        let count = u32_at(bytes, 8).unwrap_or(0) as usize;
        let (records, end) = parse_records(bytes, LIST_HEADER_LEN, count)?;
        if end != bytes.len() {
            return bad("bytes after the last instance");
        }
        Ok(Self { bytes, records })
    }

    /// Number of instances.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Instance `index`. Instances ascend by guid.
    pub fn get(&self, index: usize) -> Option<InstanceRecord<'a>> {
        record_at(self.bytes, *self.records.get(index)? as usize)
    }

    /// The instances, ascending by guid.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = InstanceRecord<'a>> + '_ {
        let bytes = self.bytes;
        self.records.iter().map(move |at| {
            // `parse` read every record once already.
            record_at(bytes, *at as usize).unwrap_or(InstanceRecord {
                guid: 0,
                level: AssetId::NONE,
                transform: InstanceTransform::IDENTITY,
                override_count: 0,
                overrides: &[],
            })
        })
    }
}

/// A checked cooked level over its bytes: its entities, with local guids, and the instances
/// placed inside it.
#[derive(Clone, Debug)]
pub struct LevelPayload<'a> {
    entities: EntityPayload<'a>,
    instances: InstanceList<'a>,
}

impl<'a> LevelPayload<'a> {
    /// Checks `bytes` and wraps them.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        let bad = |why: &str| Err(why.to_string());
        if bytes.len() < LEVEL_HEADER_LEN {
            return bad("shorter than the header");
        }
        if bytes[..4] != LEVEL_MAGIC {
            return bad("the magic is not MLVL");
        }
        let version = u16_at(bytes, 4).unwrap_or(0);
        if version != INSTANCE_FORMAT_VERSION {
            return Err(format!(
                "version {version}, and this build reads version {INSTANCE_FORMAT_VERSION}"
            ));
        }
        if bytes[6..8] != [0; 2] || bytes[16..24] != [0; 8] {
            return bad("header padding is not zero");
        }
        let entities_len = u32_at(bytes, 8).unwrap_or(0) as usize;
        let count = u32_at(bytes, 12).unwrap_or(0) as usize;
        let Some(entity_bytes) = bytes
            .get(LEVEL_HEADER_LEN..)
            .and_then(|rest| rest.get(..entities_len))
        else {
            return bad("the entities are cut short");
        };
        let entities =
            EntityPayload::parse(entity_bytes).map_err(|why| format!("its entities: {why}"))?;
        let (records, end) = parse_records(bytes, LEVEL_HEADER_LEN + entities_len, count)?;
        if end != bytes.len() {
            return bad("bytes after the last instance");
        }
        Ok(Self {
            entities,
            instances: InstanceList { bytes, records },
        })
    }

    /// The level's entities, with guids local to the level.
    pub fn entities(&self) -> &EntityPayload<'a> {
        &self.entities
    }

    /// The level's entities alone, for a caller that keeps their layout (WPART-24). They
    /// start `LEVEL_HEADER_LEN` bytes into the level, and the payload's own length
    /// says where they end.
    pub(crate) fn into_entities(self) -> EntityPayload<'a> {
        self.entities
    }

    /// The instances placed inside the level, with guids local to the level.
    pub fn instances(&self) -> &InstanceList<'a> {
        &self.instances
    }
}

/// One instance of a cell after expansion: a record of the cell's list, or one nested in a
/// level, with its place in the world worked out.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ExpandedInstance {
    /// The guid of the instance's own entity, and what its entities' guids derive from.
    pub guid: EntityGuid,
    /// The instance it is nested in.
    pub parent: Option<EntityGuid>,
    pub level: AssetId,
    /// With every enclosing instance's transform applied.
    pub transform: InstanceTransform,
    /// 1 for a record of the cell's list.
    pub depth: u8,
}

/// One override after expansion. Every instance that repeats an override of its level shares
/// one decoded copy of it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExpandedOverride {
    /// The component's registered path.
    pub type_path: Arc<str>,
    pub patch: Arc<Patch>,
    /// Depth of the instance that declared it. Deeper ones are applied first.
    pub depth: u8,
}

/// Everything a list of instances expands to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstanceExpansion {
    /// Every instance, nested ones included, in spawn order: depth first, each list
    /// ascending by guid, an instance before the ones nested in it.
    pub instances: Vec<ExpandedInstance>,
    /// Overrides by the guid of the entity they change, in the order to apply them: the
    /// deepest instance's first, so the outermost wins.
    pub overrides: BTreeMap<u64, Vec<ExpandedOverride>>,
}

impl InstanceExpansion {
    /// The overrides of the entity with this (derived) guid, in the order to apply them.
    pub fn overrides_of(&self, guid: u64) -> &[ExpandedOverride] {
        self.overrides.get(&guid).map_or(&[], Vec::as_slice)
    }
}

/// Expands a cell's instance list: every instance and every instance nested in its level,
/// to [`MAX_INSTANCE_DEPTH`], each with its guid derived and its transform composed.
///
/// `level` gives the bytes of a cooked level by asset id. The same function runs in the cook
/// (to check the expanded guids) and at activation, so both see the same instances.
///
/// What it keeps is bounded by its input, however often a level is placed: each level is
/// parsed once and each of its overrides decoded once, and an instance that repeats a level's
/// override shares that copy. The counts are capped: [`MAX_EXPANDED_INSTANCES`] instances and
/// [`MAX_EXPANDED_OVERRIDES`] overrides.
///
/// Errors: [`WorldError::InstanceDepth`] for nesting past the limit, [`WorldError::Budget`]
/// past [`MAX_EXPANDED_INSTANCES`] or [`MAX_EXPANDED_OVERRIDES`], [`WorldError::BadInstances`]
/// for a level that is missing or does not read.
pub fn expand_instances<'a>(
    list: &InstanceList<'_>,
    level: &dyn Fn(AssetId) -> Option<&'a [u8]>,
) -> Result<InstanceExpansion, WorldError> {
    let mut expander = Expander {
        level,
        levels: BTreeMap::new(),
        patches: BTreeMap::new(),
        override_count: 0,
        out: InstanceExpansion::default(),
    };
    for record in list.iter() {
        expander.expand_one(&record, None, None, &InstanceTransform::IDENTITY, 1)?;
    }
    let mut out = expander.out;
    for overrides in out.overrides.values_mut() {
        // Deepest first; a stable sort keeps a record's own order within a depth.
        overrides.sort_by_key(|o| std::cmp::Reverse(o.depth));
    }
    Ok(out)
}

fn instance_error(reason: String) -> WorldError {
    WorldError::BadInstances(reason)
}

/// A decoded override: its component path and its patch.
type Decoded = (Arc<str>, Arc<Patch>);

/// One expansion's state: what it has parsed and decoded so far, and what it has made.
struct Expander<'a, 'f> {
    level: &'f dyn Fn(AssetId) -> Option<&'a [u8]>,
    /// The records placed inside each level reached, from one parse of the level.
    levels: BTreeMap<AssetId, Rc<[InstanceRecord<'a>]>>,
    /// The overrides of the records inside levels, each decoded once: by level, record index
    /// and override index.
    patches: BTreeMap<(AssetId, usize, usize), Decoded>,
    override_count: usize,
    out: InstanceExpansion,
}

impl<'a> Expander<'a, '_> {
    /// Expands `record` and everything nested in its level. `from` is the level holding the
    /// record and its index there, `None` for a record of the cell's list.
    fn expand_one(
        &mut self,
        record: &InstanceRecord<'_>,
        from: Option<(AssetId, usize)>,
        parent: Option<EntityGuid>,
        parent_transform: &InstanceTransform,
        depth: u8,
    ) -> Result<(), WorldError> {
        if depth > MAX_INSTANCE_DEPTH {
            return Err(WorldError::InstanceDepth(MAX_INSTANCE_DEPTH));
        }
        if self.out.instances.len() >= MAX_EXPANDED_INSTANCES {
            return Err(WorldError::Budget(format!(
                "a cell's level instances expand to more than {MAX_EXPANDED_INSTANCES}"
            )));
        }
        let guid = match parent {
            None => EntityGuid(record.guid),
            Some(outer) => EntityGuid::derive(outer, EntityGuid(record.guid)),
        };
        let transform = parent_transform.then(&record.transform);
        self.out.instances.push(ExpandedInstance {
            guid,
            parent,
            level: record.level,
            transform,
            depth,
        });
        for (index, o) in record.overrides().enumerate() {
            if self.override_count >= MAX_EXPANDED_OVERRIDES {
                return Err(WorldError::Budget(format!(
                    "a cell's level instances expand to more than {MAX_EXPANDED_OVERRIDES} \
                     overrides"
                )));
            }
            // The path walks nested instances by their local guids, then names the entity.
            let mut target = guid;
            for local in o.path() {
                target = EntityGuid::derive(target, EntityGuid(local));
            }
            let key = from.map(|(asset, at)| (asset, at, index));
            let (type_path, patch) = match key.and_then(|key| self.patches.get(&key)) {
                Some(decoded) => decoded.clone(),
                None => {
                    let decoded = decode_override(&o, record.guid)?;
                    if let Some(key) = key {
                        self.patches.insert(key, decoded.clone());
                    }
                    decoded
                }
            };
            self.override_count += 1;
            self.out
                .overrides
                .entry(target.0)
                .or_default()
                .push(ExpandedOverride {
                    type_path,
                    patch,
                    depth,
                });
        }
        let nested = self.records_of(record)?;
        for (at, inner) in nested.iter().enumerate() {
            self.expand_one(
                inner,
                Some((record.level, at)),
                Some(guid),
                &transform,
                depth + 1,
            )?;
        }
        Ok(())
    }

    /// The records placed inside `record`'s level, parsing the level the first time.
    fn records_of(
        &mut self,
        record: &InstanceRecord<'_>,
    ) -> Result<Rc<[InstanceRecord<'a>]>, WorldError> {
        if let Some(records) = self.levels.get(&record.level) {
            return Ok(Rc::clone(records));
        }
        let Some(bytes) = (self.level)(record.level) else {
            return Err(instance_error(format!(
                "instance {:016x} places level {}, which is not among the payloads",
                record.guid, record.level
            )));
        };
        let payload = LevelPayload::parse(bytes)
            .map_err(|why| instance_error(format!("level {}: {why}", record.level)))?;
        let records: Rc<[InstanceRecord<'a>]> = payload.instances().iter().collect();
        self.levels.insert(record.level, Rc::clone(&records));
        Ok(records)
    }
}

/// Decodes one override of the instance `guid`.
fn decode_override(o: &InstanceOverrideRef<'_>, guid: u64) -> Result<Decoded, WorldError> {
    euc_reflect::from_binary(o.patch)
        .ok()
        .and_then(|value| Patch::from_value(&value).ok())
        .map(|patch| (Arc::from(o.type_path), Arc::new(patch)))
        .ok_or_else(|| {
            instance_error(format!(
                "an override of `{}` in instance {guid:016x} is not a patch",
                o.type_path
            ))
        })
}
