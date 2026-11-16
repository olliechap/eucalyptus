//! The cell entity payload (`MCEL`): the entities of one cell and one layer, each with its
//! persistent guid and its components as reflected values.
//!
//! ```text
//! header   16 B  magic "MCEL", version u16, type_count u16, entity_count u32, 4 zero bytes
//! types          type_count × (len u16, UTF-8 component path)       ascending, no repeats
//! entities       entity_count × (guid u64, component_count u16,
//!                  component_count × (type u16, len u32, reflection binary value))
//!                                                    ascending by guid; types ascending
//! ```
//!
//! Little-endian. A component's value is `euc_reflect::to_binary` of its reflected value and
//! its type is named by the path the ECS registers it under, so the payload carries any
//! reflected component without this crate knowing it. [`EntityPayload::parse`] checks the
//! structure once and never panics; the values themselves are decoded when an entity is
//! spawned. The file has one valid encoding of its content, like the manifest.

use crate::WorldError;

/// The payload kind name of entity payloads; the manifest stores its hash.
pub const ENTITIES_KIND: &str = "entities";
/// The first four bytes of an entity payload.
pub const ENTITY_PAYLOAD_MAGIC: [u8; 4] = *b"MCEL";
/// The entity payload version this build reads and the cook writes.
pub const ENTITY_PAYLOAD_VERSION: u16 = 1;
/// Size of the fixed header.
pub const ENTITY_PAYLOAD_HEADER_LEN: usize = 16;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// A checked entity payload over its bytes.
#[derive(Clone, Debug)]
pub struct EntityPayload<'a> {
    bytes: &'a [u8],
    types: Vec<&'a str>,
    /// Byte offset of each entity record.
    entities: Vec<u32>,
}

/// One component of a payload entity.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PayloadComponent<'a> {
    /// The component's registered path.
    pub type_path: &'a str,
    /// `euc_reflect::to_binary` of its value.
    pub value: &'a [u8],
}

impl<'a> EntityPayload<'a> {
    /// Checks `bytes` and wraps them. `what` names the payload in the error (the cell).
    pub fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        let bad = |why: &str| Err(why.to_string());
        if bytes.len() < ENTITY_PAYLOAD_HEADER_LEN {
            return bad("shorter than the header");
        }
        if bytes[..4] != ENTITY_PAYLOAD_MAGIC {
            return bad("the magic is not MCEL");
        }
        let version = u16_at(bytes, 4).unwrap_or(0);
        if version != ENTITY_PAYLOAD_VERSION {
            return Err(format!(
                "version {version}, and this build reads version {ENTITY_PAYLOAD_VERSION}"
            ));
        }
        let type_count = usize::from(u16_at(bytes, 6).unwrap_or(0));
        let entity_count = u32_at(bytes, 8).unwrap_or(0) as usize;
        if bytes[12..16] != [0; 4] {
            return bad("header padding is not zero");
        }
        // Every type needs 2 bytes and every entity 10, so counts the bytes cannot hold are
        // refused before anything is allocated for them.
        let body = bytes.len() - ENTITY_PAYLOAD_HEADER_LEN;
        if type_count.saturating_mul(2) > body || entity_count.saturating_mul(10) > body {
            return bad("the counts do not fit the bytes");
        }
        let mut at = ENTITY_PAYLOAD_HEADER_LEN;
        let mut types: Vec<&'a str> = Vec::with_capacity(type_count);
        for _ in 0..type_count {
            let Some(len) = u16_at(bytes, at) else {
                return bad("the type table is cut short");
            };
            at += 2;
            let Some(raw) = bytes.get(at..at + usize::from(len)) else {
                return bad("the type table is cut short");
            };
            at += usize::from(len);
            let Ok(path) = std::str::from_utf8(raw) else {
                return bad("a type path is not UTF-8");
            };
            if path.is_empty() || types.last().is_some_and(|last| path <= *last) {
                return bad("the type table is out of order");
            }
            types.push(path);
        }
        let mut entities = Vec::with_capacity(entity_count);
        let mut last_guid = 0u64;
        for _ in 0..entity_count {
            let Ok(offset) = u32::try_from(at) else {
                return bad("the payload is larger than 4 GiB");
            };
            entities.push(offset);
            let (Some(guid), Some(count)) = (u64_at(bytes, at), u16_at(bytes, at + 8)) else {
                return bad("an entity is cut short");
            };
            at += 10;
            if guid <= last_guid {
                return bad("the entities are out of order, or a guid is 0");
            }
            last_guid = guid;
            let mut last_type: Option<u16> = None;
            for _ in 0..count {
                let (Some(ty), Some(len)) = (u16_at(bytes, at), u32_at(bytes, at + 2)) else {
                    return bad("a component is cut short");
                };
                at += 6;
                if usize::from(ty) >= type_count || last_type.is_some_and(|last| ty <= last) {
                    return bad("a component's type is unknown or out of order");
                }
                last_type = Some(ty);
                let Some(end) = at
                    .checked_add(len as usize)
                    .filter(|end| *end <= bytes.len())
                else {
                    return bad("a component's value is cut short");
                };
                at = end;
            }
        }
        if at != bytes.len() {
            return bad("bytes after the last entity");
        }
        Ok(Self {
            bytes,
            types,
            entities,
        })
    }

    /// Number of entities.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// The component paths the payload uses, ascending.
    pub fn types(&self) -> &[&'a str] {
        &self.types
    }

    /// The guid of entity `index`. Entities ascend by guid.
    pub fn guid(&self, index: usize) -> Option<u64> {
        u64_at(self.bytes, *self.entities.get(index)? as usize)
    }

    /// The components of entity `index`, ascending by type path. Empty for an index past the
    /// end.
    pub fn components(&self, index: usize) -> impl Iterator<Item = PayloadComponent<'a>> + '_ {
        let start = self.entities.get(index).map_or(0, |at| *at as usize);
        let count = if index < self.entities.len() {
            u16_at(self.bytes, start + 8).unwrap_or(0)
        } else {
            0
        };
        let mut at = start + 10;
        (0..count).filter_map(move |_| {
            // `parse` bounded all of this; a miss ends the walk instead of panicking.
            let ty = u16_at(self.bytes, at)?;
            let len = u32_at(self.bytes, at + 2)? as usize;
            let value = self.bytes.get(at + 6..at + 6 + len)?;
            at += 6 + len;
            Some(PayloadComponent {
                type_path: self.types.get(usize::from(ty))?,
                value,
            })
        })
    }
}

/// Parses an entity payload for `cell`, as a [`WorldError::PayloadDecode`] on failure.
pub fn parse_entities(cell: crate::CellId, bytes: &[u8]) -> Result<EntityPayload<'_>, WorldError> {
    EntityPayload::parse(bytes).map_err(|reason| WorldError::PayloadDecode {
        cell,
        kind: ENTITIES_KIND,
        reason,
    })
}
