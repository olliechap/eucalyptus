//! Typed relations (ECS-13, `reviews/ecs13-ruling.md`): `Relation<R>` on the source, the
//! engine-kept reverse index `Related<R>` on the target, both kept on the component hook table
//! (ECS-09) as `ChildOf` and `Children` are (ECS-16), and the despawn policies.
//!
//! A kind joins the hook table at its first store or [`World::register_relation`] with two
//! entries, `Relation<R>`'s (check, link, unlink and the kind's [`RelationPart`]) and
//! `Related<R>`'s (a check that refuses every public insert), placed after the engine's own
//! entries in `NAME` byte order, so a despawn runs the kinds' hooks in an order that does not
//! depend on which kind a world met first. The reverse index is `Related<R>` itself, edited in
//! place: no world-side map, so queries read it and whole-world rollback copies it.
//!
//! Order of one despawn, per entity (the one ordered cascade): public hooks; engine `on_remove`
//! hooks (relation entries in `NAME` order); removal records; mark dead; then, depth-first,
//! `Children` in index order, then each kind in `NAME` order with its sources in index order
//! (`Cascade` despawns each live source, `Orphan` removes its `Relation<R>`); then storage.

use std::any::{Any, TypeId};
use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;

use crate::guid::{ComponentHooks, HookVerdict, GUID_COLUMN};
use crate::hierarchy::{check_link_column, link_target, CHILD_OF_COLUMN};
use crate::{
    ChildOf, Children, Codec, ColumnSnap, Component, EcsError, Entity, Rows, Staged, World,
    WorldSnap,
};

/// What despawning a relation's target does to the entities that relate to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DespawnPolicy {
    /// Each live source is despawned too, depth-first, in entity index order.
    Cascade,
    /// Each live source loses its `Relation<R>` (a removal: recorded if tracked).
    Orphan,
    /// The despawn is refused with [`EcsError::DespawnForbidden`], the world unchanged, while a
    /// live source outside what the despawn removes relates to an entity it would remove.
    Forbid,
}

/// A kind of relation: a marker type naming one role, such as "owned by" or "targets".
///
/// ```
/// use euc_ecs::{DespawnPolicy, Relation, RelationKind, World, WorldDesc};
///
/// struct OwnedBy;
/// impl RelationKind for OwnedBy {
///     const NAME: &'static str = "OwnedBy";
///     const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
/// }
///
/// let mut world = World::new(WorldDesc::default());
/// let owner = world.spawn();
/// let item = world.spawn();
/// world.insert(item, Relation::<OwnedBy>::new(owner))?;
/// assert_eq!(world.target::<OwnedBy>(item), Some(owner));
/// assert_eq!(world.sources::<OwnedBy>(owner), &[item]);
/// world.despawn(owner)?;
/// assert!(!world.is_alive(item));
/// # Ok::<(), euc_ecs::EcsError>(())
/// ```
pub trait RelationKind: 'static {
    /// Unique per world; orders kinds in a despawn and in [`World::relations_of`], and names the
    /// kind's snapshot column, so changing it drops the relations of older snapshots.
    /// `EntityGuid` and `ChildOf` are reserved, and a name another kind or a reflected component
    /// in the world uses panics at the kind's first store or registration.
    const NAME: &'static str;
    /// What despawning a target does to its sources.
    const ON_DESPAWN: DespawnPolicy;
}

/// The source's side of a relation of kind `R`: one target per kind. Retarget it with
/// `insert`, drop it with `remove`. A dead target and the entity itself are refused
/// ([`EcsError::Dead`], [`EcsError::RelationToSelf`]); the same target again changes nothing,
/// not even the change tick. Longer cycles are allowed. Immutable:
///
/// ```compile_fail
/// # use euc_ecs::{DespawnPolicy, Relation, RelationKind, World, WorldDesc};
/// struct Likes;
/// impl RelationKind for Likes {
///     const NAME: &'static str = "Likes";
///     const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Orphan;
/// }
/// let mut world = World::new(WorldDesc::default());
/// let e = world.spawn();
/// world.get_mut::<Relation<Likes>>(e);
/// ```
///
/// World snapshots (RON, MSNP), the state view and the state hash carry it as a built-in column
/// named [`RelationKind::NAME`], written only while a live entity holds one (ECS-43). A restore
/// needs the kind in the world it restores into: register it where the components are, with
/// [`World::register_relation`]. Whole-world rollback copies it through
/// [`crate::WorldRollbackSetBuilder::relation`].
pub struct Relation<R: RelationKind> {
    target: Entity,
    _kind: PhantomData<fn() -> R>,
}

impl<R: RelationKind> Relation<R> {
    pub fn new(target: Entity) -> Self {
        Self {
            target,
            _kind: PhantomData,
        }
    }

    pub fn target(&self) -> Entity {
        self.target
    }
}

impl<R: RelationKind> Clone for Relation<R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R: RelationKind> Copy for Relation<R> {}

impl<R: RelationKind> PartialEq for Relation<R> {
    fn eq(&self, other: &Self) -> bool {
        self.target == other.target
    }
}

impl<R: RelationKind> Eq for Relation<R> {}

impl<R: RelationKind> fmt::Debug for Relation<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relation")
            .field("kind", &R::NAME)
            .field("target", &self.target)
            .finish()
    }
}

impl<R: RelationKind> Component for Relation<R> {
    const MUTABLE: bool = false;
    #[doc(hidden)]
    const RELATION: Option<fn(&mut World)> = Some(World::register_relation::<R>);
}

/// The target's side of relations of kind `R`: every entity whose `Relation<R>` names it,
/// sorted by entity index. Kept by the engine, present exactly while the target has a source;
/// a public insert or remove is refused with [`EcsError::EngineMaintained`]. Immutable:
///
/// ```compile_fail
/// # use euc_ecs::{DespawnPolicy, Related, RelationKind, World, WorldDesc};
/// struct Likes;
/// impl RelationKind for Likes {
///     const NAME: &'static str = "Likes";
///     const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Orphan;
/// }
/// let mut world = World::new(WorldDesc::default());
/// let e = world.spawn();
/// world.get_mut::<Related<Likes>>(e);
/// ```
pub struct Related<R: RelationKind> {
    sources: Vec<Entity>,
    _kind: PhantomData<fn() -> R>,
}

impl<R: RelationKind> Related<R> {
    pub fn sources(&self) -> &[Entity] {
        &self.sources
    }
}

/// By hand, so `clone_from` keeps the list's buffer: a whole-world rollback copies it that
/// way every frame (ECS-23).
impl<R: RelationKind> Clone for Related<R> {
    fn clone(&self) -> Self {
        Self {
            sources: self.sources.clone(),
            _kind: PhantomData,
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.sources.clone_from(&source.sources);
    }
}

impl<R: RelationKind> PartialEq for Related<R> {
    fn eq(&self, other: &Self) -> bool {
        self.sources == other.sources
    }
}

impl<R: RelationKind> Eq for Related<R> {}

impl<R: RelationKind> fmt::Debug for Related<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Related")
            .field("kind", &R::NAME)
            .field("sources", &self.sources)
            .finish()
    }
}

impl<R: RelationKind> Component for Related<R> {
    const MUTABLE: bool = false;
    #[doc(hidden)]
    const RELATION: Option<fn(&mut World)> = Some(World::register_relation::<R>);
}

/// One kind's crate-private part of its `Relation<R>` hook entry: its name, policy and the
/// monomorphic functions the cascade, the `Forbid` walk and the reads call.
pub(crate) struct RelationPart {
    pub(crate) name: &'static str,
    pub(crate) policy: DespawnPolicy,
    /// The source's target, if it holds `Relation<R>`.
    pub(crate) target: fn(&World, Entity) -> Option<Entity>,
    /// The target's sources; empty when it has none.
    pub(crate) sources: for<'w> fn(&'w World, Entity) -> &'w [Entity],
    /// Despawns each live source of a dead target, in the order given.
    pub(crate) cascade: fn(&mut World, Entity, &[Entity]),
    /// Removes `Relation<R>` from each live source still naming the dead target.
    pub(crate) orphan: fn(&mut World, Entity, &[Entity]),
}

/// Which side of a kind an entry is.
#[derive(Clone, Copy)]
pub(crate) struct RelationEntry {
    pub(crate) part: &'static RelationPart,
    /// `Related<R>`'s entry rather than `Relation<R>`'s.
    pub(crate) reverse: bool,
}

struct Kind<R>(PhantomData<fn() -> R>);

impl<R: RelationKind> Kind<R> {
    const PART: &'static RelationPart = &RelationPart {
        name: R::NAME,
        policy: R::ON_DESPAWN,
        target: target_of::<R>,
        sources: sources_of::<R>,
        cascade,
        orphan: orphan::<R>,
    };

    const SOURCE: ComponentHooks = ComponentHooks {
        check: Some(relation_check::<R>),
        on_insert: Some(link::<R>),
        on_remove: Some(unlink::<R>),
        reset: None,
        despawn: None,
        relation: Some(RelationEntry {
            part: Self::PART,
            reverse: false,
        }),
    };

    const REVERSE: ComponentHooks = ComponentHooks {
        check: Some(related_check::<R>),
        on_insert: None,
        on_remove: None,
        reset: None,
        despawn: None,
        relation: Some(RelationEntry {
            part: Self::PART,
            reverse: true,
        }),
    };
}

fn target_of<R: RelationKind>(world: &World, source: Entity) -> Option<Entity> {
    world.get::<Relation<R>>(source).map(Relation::target)
}

fn sources_of<R: RelationKind>(world: &World, target: Entity) -> &[Entity] {
    world
        .get::<Related<R>>(target)
        .map_or(&[], |related| &related.sources)
}

fn relation_check<R: RelationKind>(
    world: &World,
    source: Entity,
    value: &dyn Any,
) -> Result<HookVerdict, EcsError> {
    let target = value
        .downcast_ref::<Relation<R>>()
        .expect("the Relation hook runs on its own kind")
        .target;
    if !world.is_alive(target) {
        return Err(EcsError::Dead(target.to_bits()));
    }
    if target == source {
        return Err(EcsError::RelationToSelf {
            relation: R::NAME,
            entity: source.to_bits(),
        });
    }
    if target_of::<R>(world, source) == Some(target) {
        // The same target again is not a change: no store, no change tick.
        return Ok(HookVerdict::Skip);
    }
    Ok(HookVerdict::Store)
}

fn related_check<R: RelationKind>(
    _: &World,
    _: Entity,
    _: &dyn Any,
) -> Result<HookVerdict, EcsError> {
    Err(EcsError::EngineMaintained(
        std::any::type_name::<Related<R>>(),
    ))
}

/// Adds the source to its target's `Related<R>`, in place, by binary search on entity index.
fn link<R: RelationKind>(world: &mut World, source: Entity) {
    let target = target_of::<R>(world, source).expect("on_insert runs after the store");
    if !world.is_alive(target) {
        return;
    }
    if world.get::<Related<R>>(target).is_some() {
        let related = world
            .write_in_place::<Related<R>>(target)
            .expect("checked above");
        if let Err(at) = related
            .sources
            .binary_search_by_key(&source.index(), |held| held.index())
        {
            related.sources.insert(at, source);
        }
    } else {
        // The target is alive, so the store cannot fail.
        let _ = world.insert_inner(
            target,
            Related::<R> {
                sources: vec![source],
                _kind: PhantomData,
            },
        );
    }
}

/// Takes the source out of its target's `Related<R>`, in place, removing `Related<R>` with its
/// last source. Returns at once when the target is dead, as during a despawn cascade.
fn unlink<R: RelationKind>(world: &mut World, source: Entity) {
    let Some(target) = target_of::<R>(world, source) else {
        return;
    };
    if !world.is_alive(target) {
        return;
    }
    let Some(at) = world.get::<Related<R>>(target).and_then(|related| {
        related
            .sources
            .binary_search_by_key(&source.index(), |held| held.index())
            .ok()
            .filter(|at| related.sources[*at] == source)
    }) else {
        return;
    };
    let related = world
        .write_in_place::<Related<R>>(target)
        .expect("checked above");
    related.sources.remove(at);
    if related.sources.is_empty() {
        // Present exactly while the target has a source. `remove_inner` skips the public
        // refusal, and `Related<R>` has no `on_remove`.
        let _ = world.remove_inner::<Related<R>>(target);
    }
}

/// The same for every kind: a source is despawned whatever it relates through.
fn cascade(world: &mut World, _target: Entity, sources: &[Entity]) {
    for source in sources {
        if world.is_alive(*source) {
            let _ = world.despawn_cascade(*source);
        }
    }
}

fn orphan<R: RelationKind>(world: &mut World, target: Entity, sources: &[Entity]) {
    for source in sources {
        if target_of::<R>(world, *source) == Some(target) {
            // The target is dead, so the unlink hook returns at once; the removal is recorded.
            let _ = world.remove_inner::<Relation<R>>(*source);
        }
    }
}

/// The rows of kind `R`'s snapshot column.
fn relation_rows<R: RelationKind>(world: &World) -> Rows {
    world.link_rows(
        world
            .entities()
            .filter_map(|source| Some((source, target_of::<R>(world, source)?))),
    )
}

/// Decodes rows [`check_link_column`] passed, and stores them through the hooks in entity index
/// order, so the hooks rebuild each `Related<R>`.
fn decode_relations<R: RelationKind>(
    rows: &[Option<String>],
    entities: usize,
) -> Result<Staged, EcsError> {
    let links: Vec<(usize, Entity)> = rows
        .iter()
        .take(entities)
        .enumerate()
        .filter_map(|(index, row)| Some((index, link_target(row.as_deref()?)?)))
        .collect();
    Ok(Box::new(move |world| {
        for (index, target) in links {
            // A dead entity's row is no relation.
            if world.alive[index] {
                let source = Entity {
                    index: index as u32,
                    generation: world.generations[index],
                };
                world.insert(source, Relation::<R>::new(target))?;
            }
        }
        Ok(())
    }))
}

/// One kind's sources of a dying entity, taken before it is marked dead.
pub(crate) type DyingSources = Vec<(&'static RelationPart, Vec<Entity>)>;

impl World {
    /// Adds kind `R` to this world's hook table, if it is not there yet. Its first store does
    /// this too; call it to register a kind before any entity relates through it, for example
    /// to restore a snapshot that has the kind into a new world (ECS-43), or to place it in a
    /// whole-world rollback set's world. Panics when another kind or a reflected component in
    /// this world has the name `R::NAME`, or when it is `EntityGuid` or `ChildOf`.
    pub fn register_relation<R: RelationKind>(&mut self) {
        let ty = TypeId::of::<Relation<R>>();
        if self.hook_for(ty).is_some() {
            return;
        }
        let name = R::NAME;
        assert!(
            name != GUID_COLUMN && name != CHILD_OF_COLUMN,
            "relation kind name `{name}` is reserved"
        );
        if self
            .hooks
            .iter()
            .any(|(_, hook)| hook.relation.is_some_and(|entry| entry.part.name == name))
        {
            panic!(
                "relation kind name `{name}` is taken by another kind in this world; `{}` cannot use it",
                std::any::type_name::<R>()
            );
        }
        assert!(
            self.codec_index(name).is_none(),
            "relation kind name `{name}` is taken by a reflected component in this world"
        );
        // After the engine's entries and the kinds before it in name order, before the public
        // entries (ECS-17), so a despawn's engine hooks run kinds in `NAME` order.
        let at = self
            .hooks
            .iter()
            .position(|(_, hook)| {
                hook.despawn.is_some() || hook.relation.is_some_and(|entry| entry.part.name > name)
            })
            .unwrap_or(self.hooks.len());
        self.hooks.insert(at, (ty, Kind::<R>::SOURCE));
        self.hooks
            .insert(at + 1, (TypeId::of::<Related<R>>(), Kind::<R>::REVERSE));
        let at = self
            .relation_codecs
            .partition_point(|codec| codec.name < name);
        self.relation_codecs.insert(
            at,
            Codec {
                name: (self.interners.name)(name),
                pull: Box::new(relation_rows::<R>),
                decode: Box::new(decode_relations::<R>),
                cosmetic: false,
            },
        );
        self.relation_kinds = true;
        if R::ON_DESPAWN == DespawnPolicy::Forbid {
            self.forbid_kinds = true;
        }
    }

    /// The target of `source`'s relation of kind `R`, if it has one.
    pub fn target<R: RelationKind>(&self, source: Entity) -> Option<Entity> {
        target_of::<R>(self, source)
    }

    /// The entities relating to `target` through kind `R`, sorted by entity index; empty if
    /// none. Join their data with a query's `get`.
    pub fn sources<R: RelationKind>(&self, target: Entity) -> &[Entity] {
        sources_of::<R>(self, target)
    }

    /// Every relation `source` has, as `(kind name, target)`: the hierarchy first as kind
    /// `"ChildOf"`, then the kinds in `NAME` byte order. Allocates nothing.
    pub fn relations_of(
        &self,
        source: Entity,
    ) -> impl Iterator<Item = (&'static str, Entity)> + '_ {
        let parent = self
            .get::<ChildOf>(source)
            .map(|link| (CHILD_OF_COLUMN, link.0));
        parent.into_iter().chain(
            self.source_parts().filter_map(move |part| {
                (part.target)(self, source).map(|target| (part.name, target))
            }),
        )
    }

    /// Every kind that relates to `target`, as `(kind name, sources)`, sources sorted by entity
    /// index: the hierarchy first as kind `"ChildOf"` (its sources are `Children`), then the
    /// kinds in `NAME` byte order. Only kinds with a source are listed. Allocates nothing.
    pub fn relations_to(
        &self,
        target: Entity,
    ) -> impl Iterator<Item = (&'static str, &[Entity])> + '_ {
        let children = self
            .get::<Children>(target)
            .map(|children| (CHILD_OF_COLUMN, children.0.as_slice()));
        children.into_iter().chain(
            self.source_parts()
                .map(move |part| (part.name, (part.sources)(self, target)))
                .filter(|(_, sources)| !sources.is_empty()),
        )
    }

    /// The kinds in the hook table, in `NAME` order, one part each.
    fn source_parts(&self) -> impl Iterator<Item = &'static RelationPart> + '_ {
        self.hooks
            .iter()
            .filter_map(|(_, hook)| hook.relation)
            .filter(|entry| !entry.reverse)
            .map(|entry| entry.part)
    }

    /// The kind named `name` in the hook table, if there is one.
    pub(crate) fn relation_part(&self, name: &str) -> Option<&'static RelationPart> {
        self.source_parts().find(|part| part.name == name)
    }

    /// The built-in snapshot columns, one per kind a live entity relates through, named and
    /// ordered by `NAME` (ECS-43).
    pub(crate) fn relation_columns(&self) -> impl Iterator<Item = ColumnSnap> + '_ {
        self.relation_codecs.iter().filter_map(|codec| {
            let rows = (codec.pull)(self);
            (!rows.is_empty()).then(|| ColumnSnap {
                type_name: codec.name.to_string(),
                rows,
            })
        })
    }

    /// The names of the columns [`Self::relation_columns`] would write, for the schema hash.
    pub(crate) fn relation_column_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.source_parts()
            .filter(|part| {
                self.entities()
                    .any(|entity| (part.target)(self, entity).is_some())
            })
            .map(|part| part.name)
    }

    /// Decodes and checks the columns of this world's kinds before a restore changes anything:
    /// each target alive in the snapshot's header and not the source itself. One entry per
    /// column, in `NAME` order, to run after the restore reset.
    pub(crate) fn stage_relations(&self, snap: &WorldSnap) -> Result<Vec<Staged>, EcsError> {
        let mut staged = Vec::new();
        for codec in &self.relation_codecs {
            if let Some(column) = snap.columns.iter().find(|c| c.type_name == codec.name) {
                check_link_column(snap, codec.name, "target")?;
                staged.push((codec.decode)(&column.rows, snap.generations.len())?);
            }
        }
        Ok(staged)
    }

    /// The name of the relation kind a hooked type `ty` belongs to, with its side, for messages.
    pub(crate) fn relation_type_name(&self, ty: TypeId) -> Option<String> {
        let entry = self.hook_for(ty)?.relation?;
        let side = if entry.reverse { "Related" } else { "Relation" };
        Some(format!("{side}<{}>", entry.part.name))
    }

    /// A dying entity's sources, kind by kind in `NAME` order, for the kinds whose policy acts
    /// on them (`Cascade` and `Orphan`). Taken while it is alive; allocates only when it has
    /// a source.
    pub(crate) fn dying_sources(&self, entity: Entity) -> DyingSources {
        let mut out = Vec::new();
        for part in self.source_parts() {
            if part.policy == DespawnPolicy::Forbid {
                continue;
            }
            let sources = (part.sources)(self, entity);
            if !sources.is_empty() {
                out.push((part, sources.to_vec()));
            }
        }
        out
    }

    /// Applies each kind's policy to a dead entity's sources, in the order taken.
    pub(crate) fn apply_policies(&mut self, entity: Entity, dying: DyingSources) {
        for (part, sources) in dying {
            match part.policy {
                DespawnPolicy::Cascade => (part.cascade)(self, entity, &sources),
                DespawnPolicy::Orphan => (part.orphan)(self, entity, &sources),
                // The walk found every `Forbid` source inside the despawn, which removes it.
                DespawnPolicy::Forbid => {}
            }
        }
    }

    /// The `Forbid` walk: the set a despawn of `entity` would remove (the entity, its
    /// `Children` subtree and `Cascade` sources, recursively), then a refusal naming the first
    /// live `Forbid` source outside it, by target index, kind name and source index. Runs only
    /// while a `Forbid` kind is hooked.
    pub(crate) fn check_forbid(&self, entity: Entity) -> Result<(), EcsError> {
        if !self.is_alive(entity) {
            return Ok(());
        }
        let mut set = BTreeSet::new();
        let mut stack = vec![entity];
        while let Some(at) = stack.pop() {
            if !set.insert(at.index()) {
                continue;
            }
            if let Some(children) = self.get::<Children>(at) {
                stack.extend(children.0.iter().copied().filter(|kid| self.is_alive(*kid)));
            }
            for part in self.source_parts() {
                if part.policy == DespawnPolicy::Cascade {
                    stack.extend(
                        (part.sources)(self, at)
                            .iter()
                            .copied()
                            .filter(|source| self.is_alive(*source)),
                    );
                }
            }
        }
        for index in &set {
            let target = Entity {
                index: *index,
                generation: self.generations[*index as usize],
            };
            for part in self.source_parts() {
                if part.policy != DespawnPolicy::Forbid {
                    continue;
                }
                if let Some(source) = (part.sources)(self, target)
                    .iter()
                    .find(|source| self.is_alive(**source) && !set.contains(&source.index()))
                {
                    return Err(EcsError::DespawnForbidden {
                        relation: part.name,
                        target: target.to_bits(),
                        source_entity: source.to_bits(),
                    });
                }
            }
        }
        Ok(())
    }
}
