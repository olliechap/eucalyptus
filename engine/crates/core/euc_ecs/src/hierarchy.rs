//! `ChildOf`/`Children` upkeep on the hook table (ECS-16), and the built-in `ChildOf` snapshot
//! column that carries the hierarchy through world snapshots.
//!
//! `ChildOf`'s hooks link a child into its parent's `Children` on insert and unlink it before a
//! replace, a remove and a despawn, so re-parenting and unparenting never leave a stale link.
//! Its `check` refuses a dead parent, the entity itself and any of its descendants, so a live
//! world can always restore its own snapshot and no walker meets a cycle. `Children` is the
//! engine's: its `check` refuses every public insert, and the engine writes it through
//! `insert_inner`, which never consults the hook table.

use std::any::Any;
use std::collections::BTreeMap;

use crate::guid::{ComponentHooks, HookVerdict};
use crate::{ChildOf, Children, ColumnSnap, EcsError, Entity, Rows, World, WorldSnap};

/// The snapshot column of [`ChildOf`], second after `EntityGuid`'s, reserved for it.
pub(crate) const CHILD_OF_COLUMN: &str = "ChildOf";

pub(crate) const CHILD_OF_HOOKS: ComponentHooks = ComponentHooks {
    check: Some(child_of_check),
    on_insert: Some(child_of_on_insert),
    on_remove: Some(child_of_on_remove),
    reset: None,
    despawn: None,
    relation: None,
};

pub(crate) const CHILDREN_HOOKS: ComponentHooks = ComponentHooks {
    check: Some(children_check),
    on_insert: None,
    on_remove: None,
    reset: None,
    despawn: None,
    relation: None,
};

fn child_of_check(world: &World, entity: Entity, value: &dyn Any) -> Result<HookVerdict, EcsError> {
    let parent = value
        .downcast_ref::<ChildOf>()
        .expect("the ChildOf hook runs on ChildOf")
        .0;
    if !world.is_alive(parent) {
        return Err(EcsError::Dead(parent.to_bits()));
    }
    if world.is_ancestor_or_self(entity, parent) {
        return Err(EcsError::HierarchyCycle {
            child: entity.to_bits(),
            parent: parent.to_bits(),
        });
    }
    if world.get::<ChildOf>(entity) == Some(&ChildOf(parent)) {
        // The same parent again is not a change: no store, no change tick, `Children` untouched.
        return Ok(HookVerdict::Skip);
    }
    Ok(HookVerdict::Store)
}

fn child_of_on_insert(world: &mut World, entity: Entity) {
    let parent = world
        .get::<ChildOf>(entity)
        .expect("on_insert runs after the store")
        .0;
    world.link_child(parent, entity);
}

fn child_of_on_remove(world: &mut World, entity: Entity) {
    if let Some(parent) = world.get::<ChildOf>(entity).map(|link| link.0) {
        world.unlink(parent, entity);
    }
}

fn children_check(_: &World, _: Entity, _: &dyn Any) -> Result<HookVerdict, EcsError> {
    Err(EcsError::EngineMaintained("Children"))
}

/// The entity a row of a column of links names.
pub(crate) fn link_target(hex: &str) -> Option<Entity> {
    let bits = (hex.len() == 16)
        .then(|| u64::from_str_radix(hex, 16).ok())
        .flatten()?;
    Entity::from_bits(bits)
}

/// Decodes and checks a snapshot's column of links `name` before the restore changes anything:
/// each entity named is alive in the snapshot's header and never the row's own; `noun` is what
/// the messages call it. Gives `(from, to)` for live rows, in entity index order; empty when the
/// snapshot has no such column.
pub(crate) fn check_link_column(
    snap: &WorldSnap,
    name: &str,
    noun: &str,
) -> Result<Vec<(Entity, Entity)>, EcsError> {
    let Some(column) = snap.columns.iter().find(|c| c.type_name == name) else {
        return Ok(Vec::new());
    };
    let bad = |what: String| EcsError::Snapshot(format!("{name}: {what}"));
    let live = |entity: Entity| {
        snap.alive.get(entity.index() as usize) == Some(&true)
            && snap.generations.get(entity.index() as usize) == Some(&entity.generation())
    };
    let mut links = Vec::new();
    for (index, row) in column.rows.iter().enumerate() {
        let Some(hex) = row else { continue };
        let generation = *snap
            .generations
            .get(index)
            .ok_or_else(|| bad("row past entities".into()))?;
        if snap.alive.get(index) != Some(&true) {
            continue;
        }
        let from = Entity {
            index: index as u32,
            generation,
        };
        let to = link_target(hex).ok_or_else(|| bad(format!("bad {noun} {hex:?}")))?;
        if !live(to) {
            return Err(bad(format!(
                "entity {} has a dead {noun} {}",
                from.to_bits(),
                to.to_bits()
            )));
        }
        if to == from {
            return Err(bad(format!("entity {} is its own {noun}", from.to_bits())));
        }
        links.push((from, to));
    }
    Ok(links)
}

impl World {
    /// Whether `ancestor` is `entity` or one of its `ChildOf` ancestors, walking up from
    /// `entity`. The hierarchy has no cycle, so the walk ends.
    fn is_ancestor_or_self(&self, ancestor: Entity, entity: Entity) -> bool {
        let mut at = entity;
        loop {
            if at == ancestor {
                return true;
            }
            match self.get::<ChildOf>(at) {
                Some(link) => at = link.0,
                None => return false,
            }
        }
    }

    /// Adds `child` to `parent`'s `Children`, kept sorted by entity index.
    pub(crate) fn link_child(&mut self, parent: Entity, child: Entity) {
        if !self.is_alive(parent) || parent == child {
            return;
        }
        let mut kids = self
            .get::<Children>(parent)
            .map(|children| children.0.clone())
            .unwrap_or_default();
        let Err(at) = kids.binary_search_by_key(&child.index(), |kid| kid.index()) else {
            return;
        };
        kids.insert(at, child);
        let _ = self.insert_inner(parent, Children(kids));
    }

    /// Takes `child` out of `parent`'s `Children`, removing `Children` with the last child.
    /// Returns at once when the parent is dead, as during a despawn cascade.
    pub(crate) fn unlink(&mut self, parent: Entity, child: Entity) {
        if !self.is_alive(parent) {
            return;
        }
        let Some(mut kids) = self
            .get::<Children>(parent)
            .map(|children| children.0.clone())
        else {
            return;
        };
        let Ok(at) = kids.binary_search_by_key(&child.index(), |kid| kid.index()) else {
            return;
        };
        if kids[at] != child {
            return;
        }
        kids.remove(at);
        if kids.is_empty() {
            // `Children` is present exactly when the parent has a child, a function of
            // `ChildOf`, so a restored world (which rebuilds it from `ChildOf`) matches the live
            // one. `remove_inner` skips the public refusal, and `Children` has no `on_remove`.
            let _ = self.remove_inner::<Children>(parent);
        } else {
            let _ = self.insert_inner(parent, Children(kids));
        }
    }

    /// The built-in snapshot column, present exactly when a live entity holds a `ChildOf`.
    pub(crate) fn child_of_column(&self) -> Option<ColumnSnap> {
        let links = self
            .entities()
            .filter_map(|entity| Some((entity, self.get::<ChildOf>(entity)?.0)));
        let rows = self.link_rows(links);
        (!rows.is_empty()).then(|| ColumnSnap {
            type_name: CHILD_OF_COLUMN.to_string(),
            rows,
        })
    }

    /// The rows of a built-in column of links from one entity to another, the hierarchy's or a
    /// relation kind's (ECS-43): each the `Entity::to_bits` linked to, as 16 lowercase hex
    /// digits. A world snapshot keeps entity ids, so the bits are meaningful against the
    /// snapshot's own header. Empty, not a row per entity, when there is no link.
    pub(crate) fn link_rows(&self, links: impl Iterator<Item = (Entity, Entity)>) -> Rows {
        let mut rows = Rows::new();
        for (from, to) in links {
            if rows.is_empty() {
                rows = vec![None; self.generations.len()];
            }
            rows[from.index() as usize] = Some(format!("{:016x}", to.to_bits()));
        }
        rows
    }

    /// Whether [`Self::child_of_column`] would write a column, for the schema hash.
    pub(crate) fn has_hierarchy(&self) -> bool {
        self.entities()
            .any(|entity| self.get::<ChildOf>(entity).is_some())
    }

    /// Decodes and checks a snapshot's `ChildOf` column before the restore changes anything:
    /// each parent alive in the snapshot's header, never the entity itself, and no cycle. Gives
    /// `(child, parent)` for live children, in entity index order.
    pub(crate) fn check_child_of_column(
        snap: &WorldSnap,
    ) -> Result<Vec<(Entity, Entity)>, EcsError> {
        let links = check_link_column(snap, CHILD_OF_COLUMN, "parent")?;
        let bad = |what: String| EcsError::Snapshot(format!("{CHILD_OF_COLUMN}: {what}"));
        let parents: BTreeMap<u64, u64> = links
            .iter()
            .map(|(child, parent)| (child.to_bits(), parent.to_bits()))
            .collect();
        // One walk up from each child, stopping at an entity already known to reach a root:
        // O(n) over the column. Meeting the current walk again is a cycle.
        let mut reaches_root: BTreeMap<u64, bool> = BTreeMap::new();
        let mut path = Vec::new();
        for (child, _) in &links {
            let mut at = child.to_bits();
            path.clear();
            while let Some(parent) = parents.get(&at) {
                match reaches_root.get(&at) {
                    Some(true) => break,
                    Some(false) => {
                        return Err(bad(format!("entity {} is in a cycle", child.to_bits())));
                    }
                    None => {}
                }
                reaches_root.insert(at, false);
                path.push(at);
                at = *parent;
            }
            for entity in &path {
                reaches_root.insert(*entity, true);
            }
        }
        Ok(links)
    }

    /// Inserts checked links after the restore reset, through the hook, in entity index order,
    /// so the hooks rebuild `Children`.
    pub(crate) fn restore_child_of(
        &mut self,
        links: Vec<(Entity, Entity)>,
    ) -> Result<(), EcsError> {
        for (child, parent) in links {
            self.insert(child, ChildOf(parent))?;
        }
        Ok(())
    }
}
