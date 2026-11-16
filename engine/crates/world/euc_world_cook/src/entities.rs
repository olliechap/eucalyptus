//! The entity payload writer: [`EntityPayloadBuilder`] collects a cell's entities and their
//! components in any order and writes the one valid encoding of them
//! (`euc_world::entities` documents the layout).

use std::collections::BTreeMap;

use euc_world::{
    EntityPayload, ENTITY_PAYLOAD_HEADER_LEN, ENTITY_PAYLOAD_MAGIC, ENTITY_PAYLOAD_VERSION,
};

/// Why an entity payload cannot be written.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EntityPayloadError {
    #[error("an entity has guid 0, which is reserved")]
    ZeroGuid,
    #[error("a component of entity {0:016x} has an empty type path")]
    EmptyTypePath(u64),
    #[error("entity {guid:016x} has component `{type_path}` twice with different values")]
    ComponentConflict { guid: u64, type_path: String },
    #[error("the payload has more than {0}")]
    TooMany(&'static str),
    /// The written bytes did not pass the reader. A bug in the writer, never the caller's.
    #[error("the written payload does not read back: {0}")]
    Unreadable(String),
}

/// Collects one cell's entities and writes their payload.
#[derive(Clone, Debug, Default)]
pub struct EntityPayloadBuilder {
    /// guid → component path → value bytes.
    entities: BTreeMap<u64, BTreeMap<String, Vec<u8>>>,
    conflict: Option<(u64, String)>,
}

impl EntityPayloadBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares an entity, which may have no components.
    pub fn add_entity(&mut self, guid: u64) -> &mut Self {
        self.entities.entry(guid).or_default();
        self
    }

    /// Gives entity `guid` a component: `type_path` is the path the ECS registers the type
    /// under, `value` its reflected value in `euc_reflect::to_binary` form. Adding the same
    /// component again with the same value is fine.
    pub fn add_component(&mut self, guid: u64, type_path: &str, value: &[u8]) -> &mut Self {
        let components = self.entities.entry(guid).or_default();
        match components.get(type_path) {
            Some(old) if old.as_slice() != value => {
                // Keep the smallest conflict, so the error does not depend on the order.
                let found = (guid, type_path.to_string());
                if self.conflict.as_ref().is_none_or(|worst| found < *worst) {
                    self.conflict = Some(found);
                }
            }
            Some(_) => {}
            None => {
                components.insert(type_path.to_string(), value.to_vec());
            }
        }
        self
    }

    /// [`Self::add_component`] from a reflected value.
    pub fn add_value(
        &mut self,
        guid: u64,
        type_path: &str,
        value: &euc_reflect::Value,
    ) -> &mut Self {
        self.add_component(guid, type_path, &euc_reflect::to_binary(value))
    }

    /// Number of entities so far.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Checks the content and writes the payload.
    pub fn finish(&self) -> Result<Vec<u8>, EntityPayloadError> {
        if self.entities.contains_key(&0) {
            return Err(EntityPayloadError::ZeroGuid);
        }
        if let Some((guid, type_path)) = self.conflict.clone() {
            return Err(EntityPayloadError::ComponentConflict { guid, type_path });
        }
        let mut types: Vec<&str> = Vec::new();
        for (guid, components) in &self.entities {
            for path in components.keys() {
                if path.is_empty() {
                    return Err(EntityPayloadError::EmptyTypePath(*guid));
                }
                types.push(path);
            }
        }
        types.sort_unstable();
        types.dedup();
        if types.len() > usize::from(u16::MAX) {
            return Err(EntityPayloadError::TooMany("65,535 component types"));
        }
        let Ok(entity_count) = u32::try_from(self.entities.len()) else {
            return Err(EntityPayloadError::TooMany("4,294,967,295 entities"));
        };

        let mut out = Vec::new();
        out.extend_from_slice(&ENTITY_PAYLOAD_MAGIC);
        out.extend_from_slice(&ENTITY_PAYLOAD_VERSION.to_le_bytes());
        out.extend_from_slice(&(types.len() as u16).to_le_bytes());
        out.extend_from_slice(&entity_count.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        debug_assert_eq!(out.len(), ENTITY_PAYLOAD_HEADER_LEN);
        for path in &types {
            let Ok(len) = u16::try_from(path.len()) else {
                return Err(EntityPayloadError::TooMany("65,535 bytes in a type path"));
            };
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(path.as_bytes());
        }
        for (guid, components) in &self.entities {
            let Ok(count) = u16::try_from(components.len()) else {
                return Err(EntityPayloadError::TooMany(
                    "65,535 components on an entity",
                ));
            };
            out.extend_from_slice(&guid.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            // BTreeMap order is path order, which is the type table's order.
            for (path, value) in components {
                let index = types.binary_search(&path.as_str()).unwrap_or(0) as u16;
                let Ok(len) = u32::try_from(value.len()) else {
                    return Err(EntityPayloadError::TooMany("4 GiB in a component value"));
                };
                out.extend_from_slice(&index.to_le_bytes());
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(value);
            }
        }
        if u32::try_from(out.len()).is_err() {
            return Err(EntityPayloadError::TooMany("4 GiB in a payload"));
        }
        if let Err(why) = EntityPayload::parse(&out) {
            return Err(EntityPayloadError::Unreadable(why));
        }
        Ok(out)
    }
}
