//! The level instance writers (WPART-11): [`InstanceListBuilder`] writes a cell's instance
//! list, [`LevelBuilder`] a cooked level, and [`check_instances`] expands a cell's instances
//! the way activation will and checks what comes out (`euc_world::instance` documents the
//! formats).
//!
//! A level is cooked once, under one asset id, however many times it is placed: the cook
//! gives every cell that holds an instance of it a payload record of kind
//! [`euc_world::LEVEL_KIND`] naming that asset (and one for every level nested in it, which
//! [`InstanceCheck::levels`] lists), beside the cell's own instance list of kind
//! [`euc_world::INSTANCES_KIND`].

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_reflect::Patch;
use euc_world::instance_layout::{LEVEL_HEADER_LEN, LIST_HEADER_LEN, RECORD_LEN};
use euc_world::{
    derive_instance_guid, expand_instances, InstanceList, InstanceTransform, LevelPayload,
    WorldError, INSTANCE_FORMAT_VERSION, INSTANCE_LIST_MAGIC, LEVEL_MAGIC, MAX_INSTANCE_DEPTH,
};

use crate::{EntityPayloadBuilder, EntityPayloadError};

/// One override of an instance: a patch to one component of one entity of its level.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceOverride {
    /// Local guids: the nested instances to go through, then the entity. One guid names an
    /// entity of the instance's own level.
    pub path: Vec<u64>,
    /// The component's registered path.
    pub type_path: String,
    pub patch: Patch,
}

/// One placement of a level.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceDesc {
    /// The instance's guid: unique in the world for an instance placed in a cell, unique in
    /// its level for one placed inside a level.
    pub guid: u64,
    /// The cooked level's asset.
    pub level: AssetId,
    /// Relative to what the instance is placed in: the world for a cell's instance, the
    /// enclosing level's local space for a nested one.
    pub transform: InstanceTransform,
    pub overrides: Vec<InstanceOverride>,
}

/// Why instances or a level cannot be written, or do not expand cleanly.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum InstanceError {
    #[error("an instance has guid 0, which is reserved")]
    ZeroGuid,
    #[error("instance {0:016x} has no level asset")]
    NoLevel(u64),
    #[error("instance {0:016x} was added twice with different values")]
    InstanceConflict(u64),
    #[error("instance {guid:016x} has {problem}")]
    BadTransform { guid: u64, problem: &'static str },
    #[error("instance {guid:016x} has an override whose path is empty, longer than {MAX_INSTANCE_DEPTH}, or holds guid 0")]
    BadOverridePath { guid: u64 },
    #[error("instance {guid:016x} has an override with an empty component path")]
    EmptyTypePath { guid: u64 },
    #[error("instance {guid:016x} overrides `{type_path}` of the same entity twice")]
    OverrideConflict { guid: u64, type_path: String },
    #[error("the payload has more than {0}")]
    TooMany(&'static str),
    #[error("the level's entities: {0}")]
    Entities(#[from] EntityPayloadError),
    /// The written bytes did not pass the reader. A bug in the writer, never the caller's.
    #[error("the written payload does not read back: {0}")]
    Unreadable(String),
    /// The instances do not expand: a level is missing or damaged, or nesting is too deep.
    #[error("{0}")]
    Expansion(WorldError),
    #[error("guid {0:016x} is used twice once the instances are expanded")]
    DuplicateGuid(u64),
    #[error("an override of `{type_path}` names entity {entity:016x}, which no instance spawns with that component")]
    UnusedOverride { entity: u64, type_path: String },
}

/// Collects instance records and writes them, ascending by guid.
#[derive(Clone, Debug, Default)]
pub struct InstanceListBuilder {
    instances: BTreeMap<u64, InstanceDesc>,
    /// The smallest guid added twice with different values.
    conflict: Option<u64>,
}

fn transform_problem(t: &InstanceTransform) -> Option<&'static str> {
    let p = t.position.0;
    let q = t.rotation;
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Some("a position that is not finite");
    }
    let n = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
    if !n.is_finite() || (n - 1.0).abs() > 1e-3 {
        return Some("a rotation that is not a unit quaternion");
    }
    if !(t.scale.is_finite() && t.scale > 0.0) {
        return Some("a scale that is not above 0");
    }
    None
}

impl InstanceListBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an instance. Adding the same instance again is fine. The order of a record's
    /// overrides does not matter.
    pub fn add(&mut self, mut instance: InstanceDesc) -> &mut Self {
        instance.overrides.sort_by(|a, b| {
            (a.path.as_slice(), a.type_path.as_str())
                .cmp(&(b.path.as_slice(), b.type_path.as_str()))
        });
        match self.instances.get(&instance.guid) {
            Some(old) if *old != instance => {
                if self.conflict.is_none_or(|worst| instance.guid < worst) {
                    self.conflict = Some(instance.guid);
                }
            }
            Some(_) => {}
            None => {
                self.instances.insert(instance.guid, instance);
            }
        }
        self
    }

    /// Number of instances so far.
    pub fn len(&self) -> usize {
        self.instances.len()
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    /// The level assets the instances place, ascending. Levels nested in them are found by
    /// [`check_instances`].
    pub fn levels(&self) -> BTreeSet<AssetId> {
        self.instances.values().map(|i| i.level).collect()
    }

    /// Checks the records and appends them to `out`. Returns how many.
    fn write_records(&self, out: &mut Vec<u8>) -> Result<u32, InstanceError> {
        if self.instances.contains_key(&0) {
            return Err(InstanceError::ZeroGuid);
        }
        if let Some(guid) = self.conflict {
            return Err(InstanceError::InstanceConflict(guid));
        }
        let Ok(count) = u32::try_from(self.instances.len()) else {
            return Err(InstanceError::TooMany("4,294,967,295 instances"));
        };
        for (guid, instance) in &self.instances {
            let guid = *guid;
            if instance.level == AssetId::NONE {
                return Err(InstanceError::NoLevel(guid));
            }
            if let Some(problem) = transform_problem(&instance.transform) {
                return Err(InstanceError::BadTransform { guid, problem });
            }
            let Ok(override_count) = u16::try_from(instance.overrides.len()) else {
                return Err(InstanceError::TooMany("65,535 overrides on an instance"));
            };
            let start = out.len();
            out.extend_from_slice(&guid.to_le_bytes());
            out.extend_from_slice(&instance.level.0.to_le_bytes());
            let t = &instance.transform;
            for v in [t.position.0.x, t.position.0.y, t.position.0.z] {
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            for v in [
                t.rotation.x,
                t.rotation.y,
                t.rotation.z,
                t.rotation.w,
                t.scale,
            ] {
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            out.extend_from_slice(&override_count.to_le_bytes());
            out.extend_from_slice(&[0; 2]);
            debug_assert_eq!(out.len() - start, RECORD_LEN);
            let mut last: Option<(&[u64], &str)> = None;
            for o in &instance.overrides {
                if o.path.is_empty()
                    || o.path.len() > usize::from(MAX_INSTANCE_DEPTH)
                    || o.path.contains(&0)
                {
                    return Err(InstanceError::BadOverridePath { guid });
                }
                if o.type_path.is_empty() {
                    return Err(InstanceError::EmptyTypePath { guid });
                }
                if last == Some((o.path.as_slice(), o.type_path.as_str())) {
                    return Err(InstanceError::OverrideConflict {
                        guid,
                        type_path: o.type_path.clone(),
                    });
                }
                last = Some((o.path.as_slice(), o.type_path.as_str()));
                let Ok(type_len) = u16::try_from(o.type_path.len()) else {
                    return Err(InstanceError::TooMany("65,535 bytes in a component path"));
                };
                let patch = euc_reflect::to_binary(&o.patch.to_value());
                let Ok(patch_len) = u32::try_from(patch.len()) else {
                    return Err(InstanceError::TooMany("4 GiB in a patch"));
                };
                out.push(o.path.len() as u8);
                for local in &o.path {
                    out.extend_from_slice(&local.to_le_bytes());
                }
                out.extend_from_slice(&type_len.to_le_bytes());
                out.extend_from_slice(o.type_path.as_bytes());
                out.extend_from_slice(&patch_len.to_le_bytes());
                out.extend_from_slice(&patch);
            }
        }
        Ok(count)
    }

    /// Checks the content and writes a cell's instance list (`MLIN`).
    pub fn finish(&self) -> Result<Vec<u8>, InstanceError> {
        let mut out = Vec::new();
        out.extend_from_slice(&INSTANCE_LIST_MAGIC);
        out.extend_from_slice(&INSTANCE_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out.extend_from_slice(&[0; 4]); // the count, written below
        out.extend_from_slice(&[0; 4]);
        debug_assert_eq!(out.len(), LIST_HEADER_LEN);
        let count = self.write_records(&mut out)?;
        out[8..12].copy_from_slice(&count.to_le_bytes());
        if u32::try_from(out.len()).is_err() {
            return Err(InstanceError::TooMany("4 GiB in a payload"));
        }
        if let Err(why) = InstanceList::parse(&out) {
            return Err(InstanceError::Unreadable(why));
        }
        Ok(out)
    }
}

/// Collects one level's entities, with guids local to the level, and the instances placed
/// inside it, and writes the cooked level.
#[derive(Clone, Debug, Default)]
pub struct LevelBuilder {
    /// The level's own entities. Their guids need only be unique within the level.
    pub entities: EntityPayloadBuilder,
    /// Instances of other levels placed in this one, with transforms in this level's space.
    pub instances: InstanceListBuilder,
}

impl LevelBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks the content and writes the level (`MLVL`), its entities without their
    /// components' layouts ([`EntityPayloadBuilder::finish`]).
    pub fn finish(&self) -> Result<Vec<u8>, InstanceError> {
        self.write(&self.entities.finish()?)
    }

    /// [`Self::finish`] with each component's layout hash from `registry` recorded
    /// ([`EntityPayloadBuilder::finish_with_layouts`], WPART-26).
    pub fn finish_with_layouts(
        &self,
        registry: &euc_reflect::TypeRegistry,
    ) -> Result<Vec<u8>, InstanceError> {
        self.write(&self.entities.finish_with_layouts(registry)?)
    }

    fn write(&self, entities: &[u8]) -> Result<Vec<u8>, InstanceError> {
        let Ok(entities_len) = u32::try_from(entities.len()) else {
            return Err(InstanceError::TooMany("4 GiB in a payload"));
        };
        let mut out = Vec::new();
        out.extend_from_slice(&LEVEL_MAGIC);
        out.extend_from_slice(&INSTANCE_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out.extend_from_slice(&entities_len.to_le_bytes());
        out.extend_from_slice(&[0; 4]); // the instance count, written below
        out.extend_from_slice(&[0; 8]);
        debug_assert_eq!(out.len(), LEVEL_HEADER_LEN);
        out.extend_from_slice(entities);
        let count = self.instances.write_records(&mut out)?;
        out[12..16].copy_from_slice(&count.to_le_bytes());
        if u32::try_from(out.len()).is_err() {
            return Err(InstanceError::TooMany("4 GiB in a payload"));
        }
        if let Err(why) = LevelPayload::parse(&out) {
            return Err(InstanceError::Unreadable(why));
        }
        Ok(out)
    }
}

/// What a cell's instances expand to, as the cook needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstanceCheck {
    /// The guid of every instance, nested ones included, ascending.
    pub instance_guids: Vec<u64>,
    /// The guid of every entity the instances spawn, ascending.
    pub entity_guids: Vec<u64>,
    /// Every level the cell needs, nested ones included: the cell gets one payload record
    /// of kind `level` for each.
    pub levels: BTreeSet<AssetId>,
}

/// Expands a cell's instance list as activation will and checks the result: every level is
/// there and reads, nesting is within the limit, no guid is used twice among the instances,
/// their entities and `placed` (the guids of the objects placed directly, in this cell or
/// any other the caller wants covered), and every override names an entity that is spawned
/// with that component. `levels` holds the cooked bytes of every level by asset.
///
/// The expanded guids are the ones the running world will hold, so this is the cook's
/// uniqueness check for instanced content (module spec, Level instances, Resolution).
pub fn check_instances(
    list: &[u8],
    levels: &BTreeMap<AssetId, Vec<u8>>,
    placed: &[u64],
) -> Result<InstanceCheck, InstanceError> {
    let parsed = InstanceList::parse(list).map_err(InstanceError::Unreadable)?;
    let lookup = |asset: AssetId| levels.get(&asset).map(Vec::as_slice);
    let expansion = expand_instances(&parsed, &lookup).map_err(InstanceError::Expansion)?;

    let mut check = InstanceCheck::default();
    // guid → the component paths the entity is spawned with (empty for an instance's own
    // entity).
    let mut spawned: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let mut duplicate: Option<u64> = None;
    let mut note = |guid: u64, components: Vec<String>, duplicate: &mut Option<u64>| {
        if spawned.insert(guid, components).is_some() && duplicate.is_none_or(|worst| guid < worst)
        {
            *duplicate = Some(guid);
        }
    };
    for guid in placed {
        note(*guid, Vec::new(), &mut duplicate);
    }
    // Each level parsed once, however many instances place it.
    let mut parsed_levels: BTreeMap<AssetId, LevelPayload<'_>> = BTreeMap::new();
    for instance in &expansion.instances {
        check.levels.insert(instance.level);
        check.instance_guids.push(instance.guid.0);
        note(instance.guid.0, Vec::new(), &mut duplicate);
        let Some(bytes) = lookup(instance.level) else {
            continue;
        };
        let level = match parsed_levels.entry(instance.level) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(LevelPayload::parse(bytes).map_err(InstanceError::Unreadable)?)
            }
        };
        let entities = level.entities();
        for index in 0..entities.len() {
            let Some(local) = entities.guid(index) else {
                continue;
            };
            let guid = derive_instance_guid(instance.guid.0, local);
            check.entity_guids.push(guid);
            let components = entities
                .components(index)
                .map(|c| c.type_path.to_string())
                .collect();
            note(guid, components, &mut duplicate);
        }
    }
    if let Some(guid) = duplicate {
        return Err(InstanceError::DuplicateGuid(guid));
    }
    for (entity, overrides) in &expansion.overrides {
        for o in overrides {
            let used = spawned
                .get(entity)
                .is_some_and(|components| components.iter().any(|c| **c == *o.type_path));
            if !used {
                return Err(InstanceError::UnusedOverride {
                    entity: *entity,
                    type_path: o.type_path.to_string(),
                });
            }
        }
    }
    check.instance_guids.sort_unstable();
    check.entity_guids.sort_unstable();
    Ok(check)
}
