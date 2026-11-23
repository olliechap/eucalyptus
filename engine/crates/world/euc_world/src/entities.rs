//! The cell entity payload (`MCEL`): the entities of one cell and one layer, each with its
//! persistent guid and its components as reflected values.
//!
//! ```text
//! header   16 B  magic "MCEL", version u16, type_count u16, entity_count u32, 4 zero bytes
//! types          type_count × (len u16, UTF-8 component path, layout u64)
//!                                                    ascending by path, no repeats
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
//!
//! Each type carries the [`component_layout_hash`] of the component's reflected layout when
//! the payload was cooked, or 0 when the writer did not record it (WPART-26). Activation
//! refuses a payload whose recorded layout differs from the running build's before it spawns
//! anything: the values were written for another shape of the component and would load wrong
//! or not at all. The cook keys a cell by the same hashes, so a cooked build is cooked again
//! when a layout changes and never meets this.

use std::borrow::Cow;

use crate::WorldError;

/// The payload kind name of entity payloads; the manifest stores its hash.
pub const ENTITIES_KIND: &str = "entities";
/// The first four bytes of an entity payload.
pub const ENTITY_PAYLOAD_MAGIC: [u8; 4] = *b"MCEL";
/// The entity payload version this build reads and the cook writes. Version 2 (WPART-26)
/// added each type's layout hash.
pub const ENTITY_PAYLOAD_VERSION: u16 = 2;
/// The layout hash a writer records when it does not know the component's layout. Not
/// checked at activation.
pub const LAYOUT_UNRECORDED: u64 = 0;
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
    /// Byte offset and length of each type path, already checked to be UTF-8.
    types: Cow<'a, [(u32, u16)]>,
    /// Byte offset of each entity record.
    entities: Cow<'a, [u32]>,
}

/// What [`EntityPayload::parse`] found in a payload, kept without its bytes: where each type
/// path and each entity record is. The activation pipeline keeps one per payload while it
/// spawns the payload over several ticks, so the bytes are checked once (WPART-24), in the
/// cell's arena when it can (WPART-22).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EntityLayout {
    /// Byte offset and length of each type path, already checked to be UTF-8.
    pub(crate) types: Vec<(u32, u16)>,
    /// Byte offset of each entity record.
    pub(crate) entities: Vec<u32>,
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
        // Every type needs 10 bytes and every entity 10, so counts the bytes cannot hold are
        // refused before anything is allocated for them.
        let body = bytes.len() - ENTITY_PAYLOAD_HEADER_LEN;
        if type_count.saturating_mul(10) > body || entity_count.saturating_mul(10) > body {
            return bad("the counts do not fit the bytes");
        }
        let mut at = ENTITY_PAYLOAD_HEADER_LEN;
        let mut types: Vec<(u32, u16)> = Vec::with_capacity(type_count);
        let mut last_path: Option<&str> = None;
        for _ in 0..type_count {
            let Some(len) = u16_at(bytes, at) else {
                return bad("the type table is cut short");
            };
            at += 2;
            let (Some(raw), Ok(offset)) = (bytes.get(at..at + usize::from(len)), u32::try_from(at))
            else {
                return bad("the type table is cut short");
            };
            at += usize::from(len);
            if u64_at(bytes, at).is_none() {
                return bad("the type table is cut short");
            }
            at += 8;
            let Ok(path) = std::str::from_utf8(raw) else {
                return bad("a type path is not UTF-8");
            };
            if path.is_empty() || last_path.is_some_and(|last| path <= last) {
                return bad("the type table is out of order");
            }
            last_path = Some(path);
            types.push((offset, len));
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
            types: Cow::Owned(types),
            entities: Cow::Owned(entities),
        })
    }

    /// The payload over `bytes` again from the layout [`Self::parse`] found in those same
    /// bytes, without checking them a second time. A layout of other bytes cannot make an
    /// accessor panic, only return nothing or nonsense, since every read is bounded.
    pub(crate) fn with_layout(
        bytes: &'a [u8],
        types: &'a [(u32, u16)],
        entities: &'a [u32],
    ) -> Self {
        Self {
            bytes,
            types: Cow::Borrowed(types),
            entities: Cow::Borrowed(entities),
        }
    }

    /// The length of the bytes the payload is over.
    pub(crate) fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// The layout, to keep while the bytes are borrowed elsewhere.
    pub(crate) fn into_layout(self) -> EntityLayout {
        EntityLayout {
            types: self.types.into_owned(),
            entities: self.entities.into_owned(),
        }
    }

    /// Number of entities.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// The component paths the payload uses, ascending.
    pub fn types(&self) -> impl ExactSizeIterator<Item = &'a str> + '_ {
        let bytes = self.bytes;
        self.types
            .iter()
            .map(move |&(at, len)| type_path(bytes, at, len).unwrap_or_default())
    }

    /// Each component path the payload uses with the layout hash it was written for
    /// ([`component_layout_hash`], or [`LAYOUT_UNRECORDED`]), ascending by path.
    pub fn type_layouts(&self) -> impl ExactSizeIterator<Item = (&'a str, u64)> + '_ {
        let bytes = self.bytes;
        self.types.iter().map(move |&(at, len)| {
            let path = type_path(bytes, at, len).unwrap_or_default();
            let layout = u64_at(bytes, at as usize + usize::from(len)).unwrap_or_default();
            (path, layout)
        })
    }

    /// The guid of entity `index`. Entities ascend by guid.
    pub fn guid(&self, index: usize) -> Option<u64> {
        u64_at(self.bytes, *self.entities.get(index)? as usize)
    }

    /// The components of entity `index`, ascending by type path. Empty for an index past the
    /// end.
    pub fn components(&self, index: usize) -> impl Iterator<Item = PayloadComponent<'a>> + '_ {
        let bytes = self.bytes;
        let types = &self.types;
        let start = self.entities.get(index).map_or(0, |at| *at as usize);
        let count = if index < self.entities.len() {
            u16_at(self.bytes, start + 8).unwrap_or(0)
        } else {
            0
        };
        let mut at = start + 10;
        (0..count).filter_map(move |_| {
            // `parse` bounded all of this; a miss ends the walk instead of panicking.
            let ty = u16_at(bytes, at)?;
            let len = u32_at(bytes, at + 2)? as usize;
            let value = bytes.get(at + 6..at + 6 + len)?;
            at += 6 + len;
            let &(path_at, path_len) = types.get(usize::from(ty))?;
            Some(PayloadComponent {
                type_path: type_path(bytes, path_at, path_len)?,
                value,
            })
        })
    }
}

/// The type path at `at`, `len` bytes long. `parse` checked it is UTF-8; checking again costs
/// the path's length and keeps the crate free of `unsafe`.
fn type_path(bytes: &[u8], at: u32, len: u16) -> Option<&str> {
    let at = at as usize;
    std::str::from_utf8(bytes.get(at..at + usize::from(len))?).ok()
}

/// Parses an entity payload for `cell`, as a [`WorldError::PayloadDecode`] on failure.
pub fn parse_entities(cell: crate::CellId, bytes: &[u8]) -> Result<EntityPayload<'_>, WorldError> {
    EntityPayload::parse(bytes).map_err(|reason| WorldError::PayloadDecode {
        cell,
        kind: ENTITIES_KIND,
        reason,
    })
}

/// A stable hash of a component's reflected layout: its path, kind and version, and each
/// field's name, written type and whether it is optional, through every nested type the
/// derive recorded; an enum's variants likewise. Two builds give the same hash exactly when
/// the component's values have the same shape, on every platform. Never
/// [`LAYOUT_UNRECORDED`].
///
/// Not covered (REFL-14): the element type of a container (`Vec<T>`, `Option<T>`) beyond its
/// written name, so a field added to `T` inside a `Vec<T>` does not change the hash.
pub fn component_layout_hash(info: &euc_reflect::TypeInfo) -> u64 {
    let mut hasher = Fnv(0xCBF2_9CE4_8422_2325);
    let mut open = Vec::new();
    hash_type(info, &mut hasher, &mut open);
    if hasher.0 == LAYOUT_UNRECORDED {
        1
    } else {
        hasher.0
    }
}

/// FNV-1a 64: small, stable and the same everywhere. Each piece is length-prefixed so two
/// layouts never run together into one byte string.
struct Fnv(u64);

impl Fnv {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }

    fn str(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }
}

/// Deepest nesting followed; a deeper type is hashed by its path alone.
const MAX_LAYOUT_DEPTH: usize = 32;

fn hash_type(info: &euc_reflect::TypeInfo, hasher: &mut Fnv, open: &mut Vec<&'static str>) {
    use euc_reflect::TypeKind;
    hasher.str(info.path);
    hasher.bytes(&info.version.to_le_bytes());
    let kind: u8 = match info.kind {
        TypeKind::Primitive => 1,
        TypeKind::Struct => 2,
        TypeKind::TupleStruct => 3,
        TypeKind::Enum => 4,
        TypeKind::List => 5,
        TypeKind::Map => 6,
        TypeKind::Option => 7,
        TypeKind::Opaque => 8,
    };
    hasher.bytes(&[kind]);
    // A type met again inside itself (through a box or a list) is named, not walked again.
    if open.contains(&info.path) || open.len() >= MAX_LAYOUT_DEPTH {
        hasher.bytes(b"^");
        return;
    }
    open.push(info.path);
    let fields = |fields: &[euc_reflect::FieldInfo], hasher: &mut Fnv, open: &mut Vec<_>| {
        hasher.bytes(&(fields.len() as u64).to_le_bytes());
        for field in fields {
            hasher.str(field.name);
            hasher.str(field.type_name);
            hasher.bytes(&[u8::from(field.optional)]);
            match field.field_type() {
                Some(nested) => hash_type(nested, hasher, open),
                None => hasher.bytes(b"?"),
            }
        }
    };
    fields(info.fields, hasher, open);
    hasher.bytes(&(info.variants.len() as u64).to_le_bytes());
    for variant in info.variants {
        hasher.str(variant.name);
        fields(variant.fields, hasher, open);
    }
    open.pop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::{FieldInfo, TypeInfo, TypeKind};

    static FIELDS: [FieldInfo; 1] = [FieldInfo::new("hp", "i32")];

    fn crate_info() -> TypeInfo {
        TypeInfo::leaf("Crate", TypeKind::Struct)
            .with_path("fixture::Crate")
            .with_fields(&FIELDS)
    }

    /// The hash is part of every cooked payload and every cell's cook key: a change to the
    /// algorithm fails every cooked world at activation until it is cooked again. This pins
    /// it; a deliberate change updates the value and bumps `ENTITY_PAYLOAD_VERSION`.
    #[test]
    fn the_layout_hash_of_a_fixed_type_is_pinned() {
        assert_eq!(component_layout_hash(&crate_info()), 0xBD86_7453_345A_B1F2);
    }
}
