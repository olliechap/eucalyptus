//! The runtime registry (`.mreg`): the cooked, read-only table a shipping game resolves asset
//! ids through, where the database is absent.
//!
//! Layout, little-endian, every section on a 16-byte boundary (E entries, R redirects,
//! P packages):
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 4 | magic `MREG` |
//! | 4 | 2 | version ([`REGISTRY_VERSION`]) |
//! | 6 | 2 | flags, 0 |
//! | 8 | 4 | entry count E |
//! | 12 | 4 | redirect count R |
//! | 16 | 8 | type table offset, exactly 32 + 32·(E + R) + 16·P |
//! | 24 | 4 | type count |
//! | 28 | 4 | package count P |
//! | 32 | 32·E | [`RegistryEntry`] rows sorted by id: id (16), type index (4), flags (4), package hint (4), pad (4) |
//! | 32 + 32·E | 32·R | redirects sorted by the old id: from (16), to (16) |
//! | 32 + 32·(E + R) | 16·P | packages: each `.mpak` header's build id (`u128`), in the order the cook gave them |
//! | type table offset | … | type names sorted by name, each a `u32` length and its UTF-8 bytes; the table as a whole is padded with zeros to 16 |
//! | end − 32 | 32 | blake3 of every byte before it |
//!
//! An entry's package hint is the row of its package in the package table. A registry with
//! entries lists at least one package, no build id twice, and no hint past the table; every
//! type name is used, ids are never [`AssetId::NONE`], and every redirect starts at an id with
//! no entry and reaches one within [`MAX_REDIRECT_HOPS`].
//!
//! The same entries always give the same bytes. [`RuntimeRegistry::from_bytes`] checks every
//! field and the trailer before it answers, so a cut or altered file is refused rather than
//! read. It keeps the rows decoded, 28 B per asset with the ids in an array of their own, and
//! answers lookups by binary search over the ids. Engine crates forbid `unsafe`, so the file
//! is read rather than mapped.

use std::path::Path;

use crate::{AssetDbError, AssetId};

/// The first bytes of a registry file.
pub const REGISTRY_MAGIC: [u8; 4] = *b"MREG";
/// The layout version this build reads and writes.
pub const REGISTRY_VERSION: u16 = 1;
/// Most redirects [`RuntimeRegistry::resolve`] follows before it gives up.
pub const MAX_REDIRECT_HOPS: usize = 16;

const HEADER: usize = 32;
const ROW: usize = 32;
const TRAILER: usize = 32;
const PACKAGE_ROW: usize = 16;

/// Bits of [`RegistryEntry::flags`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EntryFlags(pub u32);

impl EntryFlags {
    /// The asset came out of a source's import (a mesh of a scene), not a source file itself.
    pub const SUB_ASSET: Self = Self(1);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for EntryFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// One asset in the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RegistryEntry {
    pub id: AssetId,
    /// An index into the registry's type names ([`RuntimeRegistry::type_name`]).
    pub type_index: u32,
    pub flags: EntryFlags,
    /// Which package holds the asset: its row in the package table
    /// ([`RuntimeRegistry::packages`]).
    pub package_hint: u32,
}

fn bad(reason: impl Into<String>) -> AssetDbError {
    AssetDbError::Registry(reason.into())
}

fn align16(n: usize) -> usize {
    n.div_ceil(16) * 16
}

/// Builds a registry file from the cook's entries.
#[derive(Clone, Debug, Default)]
pub struct RegistryWriter {
    entries: std::collections::BTreeMap<AssetId, (String, EntryFlags, u32)>,
    redirects: std::collections::BTreeMap<AssetId, AssetId>,
    packages: Vec<u128>,
}

impl RegistryWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lists a package by its `.mpak` header's build id and returns its hint for
    /// [`Self::add`]. A build id can be listed once.
    pub fn package(&mut self, build_id: u128) -> Result<u32, AssetDbError> {
        if self.packages.contains(&build_id) {
            return Err(bad(format!("package {build_id:032x} is listed twice")));
        }
        let hint = u32::try_from(self.packages.len()).map_err(|_| bad("too many packages"))?;
        self.packages.push(build_id);
        Ok(hint)
    }

    /// Adds an asset in the package `package_hint` names. An id can be added once.
    pub fn add(
        &mut self,
        id: AssetId,
        type_name: &str,
        flags: EntryFlags,
        package_hint: u32,
    ) -> Result<(), AssetDbError> {
        if type_name.is_empty() {
            return Err(bad(format!("{id} has no type")));
        }
        if id == AssetId::NONE {
            return Err(bad("the none id cannot be an asset"));
        }
        if self
            .entries
            .insert(id, (type_name.to_string(), flags, package_hint))
            .is_some()
        {
            return Err(bad(format!("{id} is in the registry twice")));
        }
        Ok(())
    }

    /// Sends lookups of `from`, an id that no longer has an asset, to `to`.
    pub fn redirect(&mut self, from: AssetId, to: AssetId) -> Result<(), AssetDbError> {
        if from == to || self.redirects.insert(from, to).is_some() {
            return Err(bad(format!("{from} redirects twice or to itself")));
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The file's bytes. Every hint must name a listed package, and a redirect must start at
    /// an id with no entry and end, within [`MAX_REDIRECT_HOPS`], at one with an entry.
    pub fn finish(&self) -> Result<Vec<u8>, AssetDbError> {
        if let Some((id, _)) = self
            .entries
            .iter()
            .find(|(_, (_, _, hint))| *hint as usize >= self.packages.len())
        {
            return Err(bad(format!("{id} names a package that is not listed")));
        }
        for from in self.redirects.keys() {
            if self.entries.contains_key(from) {
                return Err(bad(format!("{from} has an entry and a redirect")));
            }
            let mut at = *from;
            for _ in 0..MAX_REDIRECT_HOPS {
                match self.redirects.get(&at) {
                    Some(next) => at = *next,
                    None => break,
                }
            }
            if !self.entries.contains_key(&at) {
                return Err(bad(format!("{from} redirects to no asset")));
            }
        }
        let count =
            |n: usize, what: &str| u32::try_from(n).map_err(|_| bad(format!("too many {what}")));
        let mut types: Vec<&str> = self.entries.values().map(|(t, _, _)| t.as_str()).collect();
        types.sort_unstable();
        types.dedup();

        let type_table = HEADER
            + ROW * (self.entries.len() + self.redirects.len())
            + PACKAGE_ROW * self.packages.len();
        let mut out = Vec::with_capacity(type_table + TRAILER);
        out.extend_from_slice(&REGISTRY_MAGIC);
        out.extend_from_slice(&REGISTRY_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count(self.entries.len(), "entries")?.to_le_bytes());
        out.extend_from_slice(&count(self.redirects.len(), "redirects")?.to_le_bytes());
        out.extend_from_slice(&(type_table as u64).to_le_bytes());
        out.extend_from_slice(&count(types.len(), "types")?.to_le_bytes());
        out.extend_from_slice(&count(self.packages.len(), "packages")?.to_le_bytes());
        for (id, (type_name, flags, hint)) in &self.entries {
            let index = types.binary_search(&type_name.as_str()).expect("listed") as u32;
            out.extend_from_slice(&id.to_bytes());
            out.extend_from_slice(&index.to_le_bytes());
            out.extend_from_slice(&flags.0.to_le_bytes());
            out.extend_from_slice(&hint.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        for (from, to) in &self.redirects {
            out.extend_from_slice(&from.to_bytes());
            out.extend_from_slice(&to.to_bytes());
        }
        for build_id in &self.packages {
            out.extend_from_slice(&build_id.to_le_bytes());
        }
        for name in &types {
            out.extend_from_slice(&count(name.len(), "bytes in a type name")?.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
        }
        out.resize(align16(out.len()), 0);
        let hash = blake3::hash(&out);
        out.extend_from_slice(hash.as_bytes());
        Ok(out)
    }

    /// Writes the file atomically.
    pub fn write_to(&self, path: &Path) -> Result<(), AssetDbError> {
        crate::write_atomic(path, &self.finish()?)
    }
}

/// A registry file, checked and ready for lookups.
#[derive(Clone, Debug)]
pub struct RuntimeRegistry {
    /// The entries' ids, searched apart from the rest of each row so a lookup touches
    /// 16 B per step.
    ids: Vec<AssetId>,
    /// Type index, flags and package hint, by the same index as `ids`.
    rows: Vec<(u32, EntryFlags, u32)>,
    redirects: Vec<(AssetId, AssetId)>,
    packages: Vec<u128>,
    types: Vec<String>,
    byte_len: usize,
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().expect("2 bytes"))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

fn id_at(bytes: &[u8], at: usize) -> AssetId {
    AssetId(u128::from_le_bytes(
        bytes[at..at + 16].try_into().expect("16 bytes"),
    ))
}

impl RuntimeRegistry {
    /// Reads and checks a registry file.
    pub fn open(path: &Path) -> Result<Self, AssetDbError> {
        let bytes = std::fs::read(path)
            .map_err(|e| AssetDbError::Io(format!("{}: {e}", path.display())))?;
        Self::from_bytes(bytes)
    }

    /// Checks a registry file's bytes: the header, every size and offset, the trailer hash,
    /// sorted unique ids, type indices and package hints in range, distinct packages, used
    /// type names, redirects that end at an asset, and zeroed padding.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, AssetDbError> {
        if bytes.len() < HEADER + TRAILER {
            return Err(bad(format!("{} bytes is too short", bytes.len())));
        }
        if bytes[..4] != REGISTRY_MAGIC {
            return Err(bad("not a registry (bad magic)"));
        }
        let version = u16_at(&bytes, 4);
        if version != REGISTRY_VERSION {
            return Err(bad(format!(
                "version {version}, this build reads {REGISTRY_VERSION}"
            )));
        }
        if u16_at(&bytes, 6) != 0 {
            return Err(bad("the header's flags are not zero"));
        }
        let entries = u32_at(&bytes, 8) as usize;
        let redirects = u32_at(&bytes, 12) as usize;
        let type_count = u32_at(&bytes, 24) as usize;
        let package_count = u32_at(&bytes, 28) as usize;
        let rows_end = entries
            .checked_add(redirects)
            .and_then(|rows| rows.checked_mul(ROW))
            .and_then(|size| size.checked_add(HEADER))
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| bad("the rows run past the end"))?;
        let packages_end = package_count
            .checked_mul(PACKAGE_ROW)
            .and_then(|size| size.checked_add(rows_end))
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| bad("the package table runs past the end"))?;
        if u64_at(&bytes, 16) != packages_end as u64 {
            return Err(bad("the type table is not after the package table"));
        }
        if package_count == 0 && entries > 0 {
            return Err(bad("entries but no package"));
        }
        let body = bytes.len() - TRAILER;
        if blake3::hash(&bytes[..body]).as_bytes() != &bytes[body..] {
            return Err(bad("the trailer hash does not match"));
        }
        let mut types = Vec::with_capacity(type_count.min(body / 4));
        let mut at = packages_end;
        for _ in 0..type_count {
            let len = (at + 4 <= body)
                .then(|| u32_at(&bytes, at) as usize)
                .ok_or_else(|| bad("the type table runs past the end"))?;
            let end = (at + 4)
                .checked_add(len)
                .filter(|end| *end <= body)
                .ok_or_else(|| bad("a type name runs past the end"))?;
            let name = std::str::from_utf8(&bytes[at + 4..end])
                .map_err(|_| bad("a type name is not UTF-8"))?;
            if name.is_empty()
                || types
                    .last()
                    .is_some_and(|last: &String| last.as_str() >= name)
            {
                return Err(bad("type names are not sorted, unique and non-empty"));
            }
            types.push(name.to_string());
            at = end;
        }
        if align16(at) != body || bytes[at..body].iter().any(|b| *b != 0) {
            return Err(bad("the type table's padding is wrong"));
        }
        let row = |index: usize| HEADER + index * ROW;
        let registry = Self {
            ids: (0..entries).map(|i| id_at(&bytes, row(i))).collect(),
            rows: (0..entries)
                .map(|i| {
                    (
                        u32_at(&bytes, row(i) + 16),
                        EntryFlags(u32_at(&bytes, row(i) + 20)),
                        u32_at(&bytes, row(i) + 24),
                    )
                })
                .collect(),
            redirects: (entries..entries + redirects)
                .map(|i| (id_at(&bytes, row(i)), id_at(&bytes, row(i) + 16)))
                .collect(),
            packages: (0..package_count)
                .map(|i| id_at(&bytes, rows_end + i * PACKAGE_ROW).0)
                .collect(),
            types,
            byte_len: bytes.len(),
        };
        if (0..entries).any(|i| u32_at(&bytes, row(i) + 28) != 0) {
            return Err(bad("an entry's padding is not zero"));
        }
        registry.check_rows()?;
        Ok(registry)
    }

    fn check_rows(&self) -> Result<(), AssetDbError> {
        if self.ids.windows(2).any(|w| w[0] >= w[1]) {
            return Err(bad("entries are not sorted by id"));
        }
        if self.ids.first() == Some(&AssetId::NONE) {
            return Err(bad("the none id is an entry"));
        }
        let mut packages = self.packages.clone();
        packages.sort_unstable();
        if packages.windows(2).any(|w| w[0] == w[1]) {
            return Err(bad("a package is listed twice"));
        }
        if let Some(entry) = self
            .entries()
            .find(|e| e.package_hint as usize >= self.packages.len())
        {
            return Err(bad(format!(
                "{} names a package the table does not have",
                entry.id
            )));
        }
        let mut used = vec![false; self.types.len()];
        if let Some(entry) = self
            .entries()
            .find(|e| e.type_index as usize >= self.types.len())
        {
            return Err(bad(format!(
                "{} names a type the table does not have",
                entry.id
            )));
        }
        for (type_index, _, _) in &self.rows {
            used[*type_index as usize] = true;
        }
        if used.contains(&false) {
            return Err(bad("a type name no entry uses"));
        }
        if self.redirects.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(bad("redirects are not sorted"));
        }
        for (from, _) in &self.redirects {
            if self.find(*from).is_some() || self.resolve(*from).is_none() {
                return Err(bad(format!("{from} redirects to no asset")));
            }
        }
        Ok(())
    }

    fn find(&self, id: AssetId) -> Option<RegistryEntry> {
        self.ids.binary_search(&id).ok().map(|i| self.entry(i))
    }

    fn entry(&self, index: usize) -> RegistryEntry {
        let (type_index, flags, package_hint) = self.rows[index];
        RegistryEntry {
            id: self.ids[index],
            type_index,
            flags,
            package_hint,
        }
    }

    /// The entry for `id`, following redirects from an id that moved or merged.
    pub fn resolve(&self, id: AssetId) -> Option<RegistryEntry> {
        let mut at = id;
        for _ in 0..=MAX_REDIRECT_HOPS {
            if let Some(entry) = self.find(at) {
                return Some(entry);
            }
            let index = self.redirects.binary_search_by_key(&at, |r| r.0).ok()?;
            at = self.redirects[index].1;
        }
        None
    }

    /// The type name of `id`'s asset, after redirects.
    pub fn type_of(&self, id: AssetId) -> Option<&str> {
        self.resolve(id).and_then(|e| self.type_name(e.type_index))
    }

    /// A type name by its index.
    pub fn type_name(&self, index: u32) -> Option<&str> {
        self.types.get(index as usize).map(String::as_str)
    }

    /// Every entry, sorted by id.
    pub fn entries(&self) -> impl Iterator<Item = RegistryEntry> + '_ {
        (0..self.ids.len()).map(|i| self.entry(i))
    }

    /// The build ids of the packages the entries live in, by package hint.
    pub fn packages(&self) -> &[u128] {
        &self.packages
    }

    /// The package hint of the package with this `.mpak` build id.
    pub fn package_index(&self, build_id: u128) -> Option<u32> {
        self.packages
            .iter()
            .position(|p| *p == build_id)
            .map(|i| i as u32)
    }

    /// Every redirect, `(from, to)`, sorted by `from`.
    pub fn redirects(&self) -> impl Iterator<Item = (AssetId, AssetId)> + '_ {
        self.redirects.iter().copied()
    }

    /// The number of assets.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The file's size in bytes.
    pub fn byte_len(&self) -> usize {
        self.byte_len
    }
}
