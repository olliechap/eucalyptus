//! Asset identity: [`AssetId`], [`ContentHash`] and [`UserId`].

use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Stable logical identity of an asset. Survives moves and renames once it is in a `.meta`.
///
/// New source assets get a time-ordered UUIDv7 ([`AssetId::new_v7`]). Sub-assets (the meshes,
/// materials and clips inside one source file) get [`AssetId::derive`]. Files loaded without a
/// `.meta`, such as through `SourceLoader`, use [`AssetId::from_path`], which changes on a move.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct AssetId(pub u128);

impl AssetId {
    pub const NONE: Self = Self(0);

    /// A new time-ordered id (UUIDv7). Tools only; the runtime never mints ids.
    pub fn new_v7() -> Self {
        Self(uuid::Uuid::now_v7().as_u128()).non_zero()
    }

    /// Deterministic id for a project-relative path, for files that have no `.meta` yet.
    pub fn from_path(path: &str) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key("euc.asset_db 2026-10 path id");
        hasher.update(path.as_bytes());
        Self::from_hash(hasher.finalize())
    }

    /// Deterministic sub-asset id: a blake3 keyed hash of the parent id and the sub-path.
    pub fn derive(parent: AssetId, sub_path: &str) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key("euc.asset_db 2026-10 sub-asset id");
        hasher.update(&parent.to_bytes());
        hasher.update(sub_path.as_bytes());
        Self::from_hash(hasher.finalize())
    }

    pub fn to_bytes(self) -> [u8; 16] {
        self.0.to_le_bytes()
    }

    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(u128::from_le_bytes(bytes))
    }

    /// Reads a UUID string (`0190f3a2-7c41-7b9e-9d1a-5c2e8f0b4d11`) or 32 hex digits.
    pub fn parse(text: &str) -> Option<Self> {
        let hex: String = text.chars().filter(|c| *c != '-').collect();
        if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u128::from_str_radix(&hex, 16).ok().map(Self)
    }

    fn from_hash(hash: blake3::Hash) -> Self {
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&hash.as_bytes()[..16]);
        Self(u128::from_be_bytes(bytes)).non_zero()
    }

    fn non_zero(self) -> Self {
        if self == Self::NONE {
            Self(1)
        } else {
            self
        }
    }
}

impl fmt::Display for AssetId {
    /// UUID form: `0190f3a2-7c41-7b9e-9d1a-5c2e8f0b4d11`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex = format!("{:032x}", self.0);
        write!(
            f,
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    }
}

/// Reflected as its UUID text, the form `.meta` files and scenes write, so components that
/// name an asset (replication's `NetReplicate::template`) can be reflected.
impl euc_reflect::Reflect for AssetId {
    fn type_name(&self) -> &'static str {
        "AssetId"
    }

    fn type_info() -> &'static euc_reflect::TypeInfo {
        static INFO: euc_reflect::TypeInfo =
            euc_reflect::TypeInfo::leaf("AssetId", euc_reflect::TypeKind::Primitive);
        &INFO
    }

    fn to_value(&self) -> euc_reflect::Value {
        euc_reflect::Value::Str(self.to_string())
    }
}

impl euc_reflect::FromReflect for AssetId {
    fn from_value(value: &euc_reflect::Value) -> Result<Self, euc_reflect::ReflectError> {
        let bad = || euc_reflect::ReflectError::Type {
            name: "AssetId".to_string(),
            expected: "an asset id as UUID text".to_string(),
            found: format!("{value:?}"),
        };
        match value {
            euc_reflect::Value::Str(text) => AssetId::parse(text).ok_or_else(bad),
            _ => Err(bad()),
        }
    }
}

impl Serialize for AssetId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for AssetId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        AssetId::parse(&text).ok_or_else(|| D::Error::custom(format!("bad asset id `{text}`")))
    }
}

/// blake3-256 of a byte blob (a source file or a cooked artifact).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct ContentHash(pub [u8; 32]);

impl ContentHash {
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// Incremental hashing, for streamed files and multi-part keys.
    pub fn hasher() -> ContentHasher {
        ContentHasher(blake3::Hasher::new())
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Reads `b3:<64 hex digits>` or the bare hex digits.
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix("b3:").unwrap_or(text);
        if hex.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(hex.get(index * 2..index * 2 + 2)?, 16).ok()?;
        }
        Some(Self(out))
    }

    /// The first eight bytes as a number, for small keys such as a package block hash.
    pub fn prefix_u64(&self) -> u64 {
        u64::from_le_bytes(self.0[..8].try_into().unwrap_or_default())
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "b3:{}", self.to_hex())
    }
}

impl Serialize for ContentHash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ContentHash {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        ContentHash::parse(&text)
            .ok_or_else(|| D::Error::custom(format!("bad content hash `{text}`")))
    }
}

/// Incremental [`ContentHash`]. Length-prefix fields with [`ContentHasher::field`] when one
/// key is built from several values, so `("ab", "c")` and `("a", "bc")` differ.
#[derive(Clone)]
pub struct ContentHasher(blake3::Hasher);

impl ContentHasher {
    pub fn update(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.update(bytes);
        self
    }

    /// Adds one length-prefixed field.
    pub fn field(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.update(&(bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
        self
    }

    pub fn finish(&self) -> ContentHash {
        ContentHash(*self.0.finalize().as_bytes())
    }
}

impl fmt::Debug for ContentHasher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ContentHasher")
    }
}

/// A person, as provenance and approvals name them: `u:alice`. Only a person approves.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UserId(pub String);

impl UserId {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for UserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::FromReflect;

    #[test]
    fn ids_round_trip_through_text_and_bytes() {
        let id = AssetId::new_v7();
        assert_ne!(id, AssetId::NONE);
        assert_eq!(AssetId::parse(&id.to_string()), Some(id));
        assert_eq!(AssetId::from_bytes(id.to_bytes()), id);
        // UUIDv7 puts the version nibble at the start of the third group.
        assert_eq!(id.to_string().as_bytes()[14], b'7');
        assert!(AssetId::parse("not-an-id").is_none());
        let later = AssetId::new_v7();
        assert!(later >= id, "v7 ids are time ordered");
    }

    #[test]
    fn ids_reflect_as_their_uuid_text() {
        use euc_reflect::{Reflect, Value};
        let id = AssetId::from_path("meshes/box.gltf");
        let value = id.to_value();
        assert_eq!(value, Value::Str(id.to_string()));
        assert_eq!(AssetId::from_value(&value).unwrap(), id);
        assert!(AssetId::from_value(&Value::Str("box".into())).is_err());
        assert!(AssetId::from_value(&Value::I64(1)).is_err());
        let info = <AssetId as Reflect>::type_info();
        assert_eq!(info.name, "AssetId");
        assert_eq!(info.kind, euc_reflect::TypeKind::Primitive);
        assert_eq!(
            Some(id).to_value(),
            Value::Enum {
                variant: "Some".into(),
                payload: Box::new(value),
            }
        );
    }

    #[test]
    fn derived_ids_and_hashes_are_stable_golden_values() {
        let parent = AssetId::from_path("meshes/box.gltf");
        assert_eq!(parent, AssetId::from_path("meshes/box.gltf"));
        assert_eq!(
            AssetId::derive(parent, "mesh/box"),
            AssetId::derive(parent, "mesh/box")
        );
        assert_ne!(
            AssetId::derive(parent, "mesh/box"),
            AssetId::derive(parent, "mesh/lid")
        );
        // blake3 of the empty input, from the blake3 reference vectors.
        assert_eq!(
            ContentHash::of(b"").to_hex(),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
        let hash = ContentHash::of(b"png");
        assert_eq!(ContentHash::parse(&hash.to_string()), Some(hash));
        let mut a = ContentHash::hasher();
        a.field(b"ab").field(b"c");
        let mut b = ContentHash::hasher();
        b.field(b"a").field(b"bc");
        assert_ne!(a.finish(), b.finish());
    }
}
