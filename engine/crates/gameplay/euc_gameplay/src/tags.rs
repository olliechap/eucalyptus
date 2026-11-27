//! Gameplay tags (GAME-02): hierarchical names such as `State.Stunned` or `Damage.Fire`,
//! interned to [`TagId`]s by a [`TagRegistry`] and held in [`TagSet`] bitsets.
//!
//! A tag's parents are the prefixes of its name, so `Damage.Fire` is a `Damage`. A set holds the
//! tags added to it and, beside them, every parent of those tags, so asking whether it has
//! `Damage` is one bit test whichever kind of damage was added.
//!
//! Ids are stable: a registry made from a list numbers the tags in name order, and a tag
//! registered later is appended, so existing ids never change. A renamed tag keeps its id
//! through a redirect from the old name.

use std::collections::BTreeMap;

use euc_ecs::{Component, Resource};
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::GameplayError;

/// The most tags a registry holds.
pub const MAX_TAGS: usize = u16::MAX as usize;
/// Tags a [`TagSet`] holds without allocating.
pub const INLINE_TAGS: usize = 256;

/// An interned gameplay tag.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Reflect,
)]
pub struct TagId(pub u16);

impl TagId {
    /// No tag: never registered (a registry holds at most [`MAX_TAGS`] tags, ids below it), so
    /// no name, parent or resistance matches it. Untyped effect damage carries it.
    pub const NONE: TagId = TagId(u16::MAX);
}

/// The `tags.ron` asset: tag names and redirects from old names.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TagTable {
    pub tags: Vec<String>,
    #[serde(default)]
    pub redirects: Vec<(String, String)>,
}

/// Every tag a game uses, with its parent.
#[derive(Clone, Debug, Default)]
pub struct TagRegistry {
    names: Vec<String>,
    parents: Vec<Option<TagId>>,
    /// Each tag and its parents, as a set.
    lineage: Vec<TagBits>,
    by_name: BTreeMap<String, TagId>,
}

fn check_name(name: &str) -> Result<(), GameplayError> {
    let ok = !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
    if ok {
        Ok(())
    } else {
        Err(GameplayError::Tag(format!(
            "`{name}` is not a tag name: dot-separated parts of letters, digits and `_`"
        )))
    }
}

impl TagRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tags in `table`, with their parents, numbered in name order; then its redirects.
    pub fn from_table(table: &TagTable) -> Result<Self, GameplayError> {
        let mut all: Vec<&str> = Vec::new();
        for name in &table.tags {
            check_name(name)?;
            let mut end = 0;
            for part in name.split('.') {
                end += part.len();
                all.push(&name[..end]);
                end += 1;
            }
        }
        all.sort_unstable();
        all.dedup();
        let mut registry = Self::new();
        for name in all {
            registry.register(name)?;
        }
        for (from, to) in &table.redirects {
            registry.redirect(from, to)?;
        }
        Ok(registry)
    }

    /// Parses a `tags.ron` asset.
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let table: TagTable = euc_reflect::from_ron(text)
            .map_err(|e| GameplayError::Tag(format!("tags.ron: {e}")))?;
        Self::from_table(&table)
    }

    /// The tag named `name`, registering it and any missing parents at the end.
    pub fn register(&mut self, name: &str) -> Result<TagId, GameplayError> {
        if let Some(id) = self.by_name.get(name) {
            return Ok(*id);
        }
        check_name(name)?;
        let parent = match name.rsplit_once('.') {
            Some((parent, _)) => Some(self.register(parent)?),
            None => None,
        };
        if self.names.len() >= MAX_TAGS {
            return Err(GameplayError::Tag(format!(
                "a registry holds at most {MAX_TAGS} tags"
            )));
        }
        let id = TagId(self.names.len() as u16);
        let mut lineage =
            parent.map_or_else(TagBits::default, |p| self.lineage[p.0 as usize].clone());
        lineage.insert(id);
        self.names.push(name.to_string());
        self.parents.push(parent);
        self.lineage.push(lineage);
        self.by_name.insert(name.to_string(), id);
        Ok(id)
    }

    /// Makes `from` another name for the existing tag `to`, for a rename.
    pub fn redirect(&mut self, from: &str, to: &str) -> Result<(), GameplayError> {
        check_name(from)?;
        let id = self
            .get(to)
            .ok_or_else(|| GameplayError::Tag(format!("redirect to unknown tag `{to}`")))?;
        match self.by_name.get(from) {
            Some(existing) if *existing != id => Err(GameplayError::Tag(format!(
                "`{from}` is already a tag of its own"
            ))),
            _ => {
                self.by_name.insert(from.to_string(), id);
                Ok(())
            }
        }
    }

    /// The tag named `name`, through redirects.
    pub fn get(&self, name: &str) -> Option<TagId> {
        self.by_name.get(name).copied()
    }

    /// The tag's own (current) name.
    pub fn name(&self, tag: TagId) -> Option<&str> {
        self.names.get(tag.0 as usize).map(String::as_str)
    }

    pub fn parent(&self, tag: TagId) -> Option<TagId> {
        self.parents.get(tag.0 as usize).copied().flatten()
    }

    /// Whether `tag` is `ancestor` or under it.
    pub fn is_a(&self, tag: TagId, ancestor: TagId) -> bool {
        self.lineage
            .get(tag.0 as usize)
            .is_some_and(|l| l.contains(ancestor))
    }

    /// The tags directly under `tag`, in id order.
    pub fn children(&self, tag: TagId) -> impl Iterator<Item = TagId> + '_ {
        self.parents
            .iter()
            .enumerate()
            .filter(move |(_, p)| **p == Some(tag))
            .map(|(i, _)| TagId(i as u16))
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// A set of the named tags.
    pub fn set(&self, names: &[&str]) -> Result<TagSet, GameplayError> {
        let mut set = TagSet::new();
        for name in names {
            let tag = self
                .get(name)
                .ok_or_else(|| GameplayError::Tag(format!("unknown tag `{name}`")))?;
            set.insert(tag, self);
        }
        Ok(set)
    }
}

/// Tag ids as bits: the first [`INLINE_TAGS`] inline, the rest in a sorted list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
pub struct TagBits {
    inline: [u32; INLINE_TAGS / 32],
    overflow: Vec<u16>,
}

impl TagBits {
    pub fn contains(&self, tag: TagId) -> bool {
        let i = tag.0 as usize;
        if i < INLINE_TAGS {
            self.inline[i / 32] & (1 << (i % 32)) != 0
        } else {
            self.overflow.binary_search(&tag.0).is_ok()
        }
    }

    pub fn insert(&mut self, tag: TagId) {
        let i = tag.0 as usize;
        if i < INLINE_TAGS {
            self.inline[i / 32] |= 1 << (i % 32);
        } else if let Err(at) = self.overflow.binary_search(&tag.0) {
            self.overflow.insert(at, tag.0);
        }
    }

    fn union(&mut self, other: &TagBits) {
        for (a, b) in self.inline.iter_mut().zip(other.inline) {
            *a |= b;
        }
        for tag in &other.overflow {
            self.insert(TagId(*tag));
        }
    }

    /// Whether every tag in `other` is here.
    pub fn contains_all(&self, other: &TagBits) -> bool {
        self.inline
            .iter()
            .zip(other.inline)
            .all(|(a, b)| a & b == b)
            && other.overflow.iter().all(|t| self.contains(TagId(*t)))
    }

    /// Whether any tag in `other` is here.
    pub fn contains_any(&self, other: &TagBits) -> bool {
        self.inline
            .iter()
            .zip(other.inline)
            .any(|(a, b)| a & b != 0)
            || other.overflow.iter().any(|t| self.contains(TagId(*t)))
    }

    pub fn is_empty(&self) -> bool {
        self.inline.iter().all(|w| *w == 0) && self.overflow.is_empty()
    }

    /// The tags, in id order.
    pub fn iter(&self) -> impl Iterator<Item = TagId> + '_ {
        (0..INLINE_TAGS)
            .filter(|i| self.inline[i / 32] & (1 << (i % 32)) != 0)
            .map(|i| TagId(i as u16))
            .chain(self.overflow.iter().map(|t| TagId(*t)))
    }
}

/// The tags an entity, effect or ability carries. Queries match a tag's children: a set holding
/// `Damage.Fire` has `Damage`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
pub struct TagSet {
    /// The tags added.
    explicit: TagBits,
    /// The tags added and all their parents.
    implied: TagBits,
}

impl Component for TagSet {}

/// The game's registry, as a resource, for systems that resolve or grant tags.
impl Resource for TagRegistry {}

impl TagSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, tag: TagId, registry: &TagRegistry) {
        self.explicit.insert(tag);
        match registry.lineage.get(tag.0 as usize) {
            Some(lineage) => self.implied.union(lineage),
            None => self.implied.insert(tag),
        }
    }

    /// Removes `tag` as added; its parents stay while another added tag is under them.
    pub fn remove(&mut self, tag: TagId, registry: &TagRegistry) -> bool {
        if !self.explicit.contains(tag) {
            return false;
        }
        let kept: Vec<TagId> = self.explicit.iter().filter(|t| *t != tag).collect();
        *self = Self::new();
        for t in kept {
            self.insert(t, registry);
        }
        true
    }

    /// Whether the set has `tag` or a tag under it.
    pub fn has(&self, tag: TagId) -> bool {
        self.implied.contains(tag)
    }

    /// Whether `tag` itself was added.
    pub fn has_exact(&self, tag: TagId) -> bool {
        self.explicit.contains(tag)
    }

    /// Whether the set has every tag added to `other` (or a tag under each).
    pub fn has_all(&self, other: &TagSet) -> bool {
        self.implied.contains_all(&other.explicit)
    }

    /// Whether the set has any tag added to `other` (or a tag under one).
    pub fn has_any(&self, other: &TagSet) -> bool {
        self.implied.contains_any(&other.explicit)
    }

    /// The tags added, in id order.
    pub fn iter(&self) -> impl Iterator<Item = TagId> + '_ {
        self.explicit.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.explicit.is_empty()
    }

    /// The names of the tags added, in id order.
    pub fn names<'r>(&self, registry: &'r TagRegistry) -> Vec<&'r str> {
        self.iter().filter_map(|t| registry.name(t)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::FromReflect;

    fn registry() -> TagRegistry {
        TagRegistry::from_ron(
            r#"(
                tags: ["State.Stunned", "Damage.Fire", "Damage.Physical.Blunt", "State.Dead"],
                redirects: [("Damage.Burn", "Damage.Fire")],
            )"#,
        )
        .unwrap()
    }

    #[test]
    fn tags_are_numbered_in_name_order_with_their_parents() {
        let r = registry();
        let names: Vec<_> = (0..r.len() as u16)
            .map(|i| r.name(TagId(i)).unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "Damage",
                "Damage.Fire",
                "Damage.Physical",
                "Damage.Physical.Blunt",
                "State",
                "State.Dead",
                "State.Stunned"
            ]
        );
        let blunt = r.get("Damage.Physical.Blunt").unwrap();
        assert_eq!(r.parent(blunt), r.get("Damage.Physical"));
        assert_eq!(r.get("Damage.Burn"), r.get("Damage.Fire"));
        let children: Vec<_> = r.children(r.get("Damage").unwrap()).collect();
        assert_eq!(children, [TagId(1), TagId(2)]);
        assert!(TagRegistry::from_ron(r#"(tags: ["Bad..Name"])"#).is_err());
    }

    #[test]
    fn registering_later_never_renumbers() {
        let mut r = registry();
        let before: Vec<_> = (0..r.len() as u16).map(TagId).collect();
        let ice = r.register("Damage.Ice.Shard").unwrap();
        assert_eq!(ice, TagId(8), "Damage.Ice is 7, appended first");
        assert_eq!(r.name(TagId(7)), Some("Damage.Ice"));
        for id in before {
            assert_eq!(r.get(r.name(id).unwrap().to_string().as_str()), Some(id));
        }
        assert!(r.is_a(ice, r.get("Damage").unwrap()));
        assert!(r.redirect("State.Dead", "State.Stunned").is_err());
    }

    #[test]
    fn tag_hierarchy_queries() {
        let r = registry();
        let tag = |n| r.get(n).unwrap();
        let mut set = r.set(&["Damage.Physical.Blunt", "State.Stunned"]).unwrap();
        assert!(set.has(tag("Damage")));
        assert!(set.has(tag("Damage.Physical")));
        assert!(!set.has(tag("Damage.Fire")));
        assert!(!set.has_exact(tag("Damage")));
        assert!(set.has_all(&r.set(&["Damage", "State"]).unwrap()));
        assert!(!set.has_all(&r.set(&["Damage", "State.Dead"]).unwrap()));
        assert!(set.has_any(&r.set(&["State.Dead", "Damage.Physical"]).unwrap()));
        assert!(!set.has_any(&r.set(&["State.Dead", "Damage.Fire"]).unwrap()));
        // An empty requirement holds; an empty block list blocks nothing.
        assert!(set.has_all(&TagSet::new()));
        assert!(!set.has_any(&TagSet::new()));

        set.insert(tag("Damage.Fire"), &r);
        assert!(set.remove(tag("Damage.Physical.Blunt"), &r));
        assert!(set.has(tag("Damage")), "Fire keeps Damage");
        assert!(!set.has(tag("Damage.Physical")));
        assert!(set.remove(tag("Damage.Fire"), &r));
        assert!(!set.has(tag("Damage")));
        assert_eq!(set.names(&r), ["State.Stunned"]);
    }

    #[test]
    fn sets_spill_past_the_inline_bits() {
        let mut r = TagRegistry::new();
        let names: Vec<String> = (0..300).map(|i| format!("Bulk.T{i:03}")).collect();
        let ids: Vec<TagId> = names.iter().map(|n| r.register(n).unwrap()).collect();
        let mut set = TagSet::new();
        set.insert(ids[290], &r);
        assert!(ids[290].0 as usize >= INLINE_TAGS);
        assert!(set.has(ids[290]));
        assert!(set.has(r.get("Bulk").unwrap()));
        assert!(!set.has(ids[289]));
        let mut want = TagSet::new();
        want.insert(ids[290], &r);
        want.insert(ids[3], &r);
        assert!(!set.has_all(&want));
        assert!(set.has_any(&want));
        let back = TagSet::from_value(&set.to_value()).unwrap();
        assert_eq!(back, set);
    }
}
