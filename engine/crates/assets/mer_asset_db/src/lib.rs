//! Phase 1 slice of `mer_asset_db`: stable ids and lookup by path.
//!
//! `ContentHash::of` is a stable stub hash. It is not blake3. The rest of the
//! database (registry, provenance, redirects) is still to do.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// Stable logical identity of an asset.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct AssetId(pub u128);

impl AssetId {
    pub const NONE: Self = Self(0);

    /// Deterministic id for a project-relative path. The database still has to
    /// [`AssetDb::assign_path`] before [`AssetDb::lookup_path`] returns it.
    pub fn from_path(path: &str) -> Self {
        let id = Self(hash128(path.as_bytes()));
        if id == Self::NONE {
            Self(1)
        } else {
            id
        }
    }

    /// Deterministic sub-asset id from a parent and a sub-path.
    pub fn derive(parent: AssetId, sub_path: &str) -> Self {
        let mut bytes = parent.to_bytes().to_vec();
        bytes.extend(sub_path.as_bytes());
        let id = Self(hash128(&bytes));
        if id == Self::NONE {
            Self(1)
        } else {
            id
        }
    }

    pub fn to_bytes(self) -> [u8; 16] {
        self.0.to_le_bytes()
    }

    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(u128::from_le_bytes(bytes))
    }
}

/// 32-byte content hash. This stub mixes the bytes with FNV-1a. It is stable
/// across platforms and it is not blake3.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ContentHash(pub [u8; 32]);

impl ContentHash {
    pub fn of(bytes: &[u8]) -> Self {
        let mut out = [0u8; 32];
        for (index, word) in out.chunks_mut(8).enumerate() {
            let mut hash = 0xcbf29ce484222325u64 ^ (index as u64).wrapping_mul(0x9e3779b97f4a7c15);
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            word.copy_from_slice(&hash.to_le_bytes());
        }
        Self(out)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetMeta {
    pub dependencies: Vec<AssetId>,
    pub provenance: String,
}

/// Assigns an [`AssetId`] to a path and looks it up again.
#[derive(Clone, Debug, Default)]
pub struct AssetDb {
    by_path: BTreeMap<String, AssetId>,
    meta: BTreeMap<AssetId, AssetMeta>,
}

impl AssetDb {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn assign_path(&mut self, path: &str) -> AssetId {
        let id = AssetId::from_path(path);
        self.by_path.insert(path.to_string(), id);
        id
    }

    pub fn lookup_path(&self, path: &str) -> Option<AssetId> {
        self.by_path.get(path).copied()
    }

    pub fn set_dependencies(&mut self, id: AssetId, dependencies: Vec<AssetId>) {
        self.meta.entry(id).or_default().dependencies = dependencies;
    }

    pub fn dependencies(&self, id: AssetId) -> &[AssetId] {
        self.meta
            .get(&id)
            .map(|meta| meta.dependencies.as_slice())
            .unwrap_or(&[])
    }

    pub fn set_provenance(&mut self, id: AssetId, provenance: impl Into<String>) {
        self.meta.entry(id).or_default().provenance = provenance.into();
    }

    pub fn provenance(&self, id: AssetId) -> &str {
        self.meta
            .get(&id)
            .map(|meta| meta.provenance.as_str())
            .unwrap_or("")
    }

    pub fn search(&self, query: &str) -> Vec<String> {
        self.by_path
            .iter()
            .filter(|(path, _)| path.contains(query))
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Empty paths, and dependencies that were never assigned.
    pub fn validate(&self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        let known: std::collections::BTreeSet<AssetId> = self.by_path.values().copied().collect();
        for path in self.by_path.keys() {
            if path.is_empty() {
                issues.push(ValidationIssue::EmptyPath);
            }
        }
        for (parent, meta) in &self.meta {
            for missing in &meta.dependencies {
                if !known.contains(missing) {
                    issues.push(ValidationIssue::MissingDependency {
                        parent: *parent,
                        missing: *missing,
                    });
                }
            }
        }
        issues
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationIssue {
    EmptyPath,
    MissingDependency { parent: AssetId, missing: AssetId },
}

fn hash128(bytes: &[u8]) -> u128 {
    let mut lo = 0xcbf29ce484222325u64;
    let mut hi = 0x84222325cbf29ce4u64;
    for byte in bytes {
        lo ^= u64::from(*byte);
        lo = lo.wrapping_mul(0x100000001b3);
        hi ^= u64::from(*byte).rotate_left(3);
        hi = hi.wrapping_mul(0x100000001b3);
    }
    (u128::from(hi) << 64) | u128::from(lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_ids_are_stable_and_lookup_waits_for_assignment() {
        let mut db = AssetDb::new();
        assert_eq!(db.lookup_path("sprites/coin.png"), None);
        let id = db.assign_path("sprites/coin.png");
        assert_ne!(id, AssetId::NONE);
        assert_eq!(id, AssetId::from_path("sprites/coin.png"));
        assert_eq!(db.lookup_path("sprites/coin.png"), Some(id));
        assert_eq!(db.assign_path("sprites/coin.png"), id);
        assert_ne!(AssetId::from_path("sprites/other.png"), id);
    }

    #[test]
    fn derive_and_content_hash_are_stable() {
        let parent = AssetId::from_path("atlas.png");
        assert_eq!(
            AssetId::derive(parent, "frame/0"),
            AssetId::derive(parent, "frame/0")
        );
        assert_ne!(
            AssetId::derive(parent, "frame/0"),
            AssetId::derive(parent, "frame/1")
        );
        assert_eq!(ContentHash::of(b"png"), ContentHash::of(b"png"));
        assert_ne!(ContentHash::of(b"png"), ContentHash::of(b"wav"));
        assert_eq!(AssetId::from_bytes(parent.to_bytes()), parent);
    }

    #[test]
    fn metadata_dependencies_and_search() {
        let mut db = AssetDb::new();
        let parent = db.assign_path("meshes/box.gltf");
        let child = db.assign_path("meshes/box.bin");
        db.set_dependencies(parent, vec![child]);
        db.set_provenance(parent, "imported");
        assert_eq!(db.dependencies(parent), &[child]);
        assert_eq!(db.provenance(parent), "imported");
        assert!(db.validate().is_empty());
        db.set_dependencies(parent, vec![AssetId(99)]);
        assert!(matches!(
            db.validate().as_slice(),
            [ValidationIssue::MissingDependency { .. }]
        ));
        db.assign_path("");
        assert!(db.validate().contains(&ValidationIssue::EmptyPath));
        assert_eq!(
            db.search("box"),
            vec!["meshes/box.bin".to_string(), "meshes/box.gltf".to_string()]
        );
    }
}
