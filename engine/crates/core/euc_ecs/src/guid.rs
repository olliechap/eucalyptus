//! `EntityGuid` and the per-world index from guid to entity (ECS-09), kept by the world's
//! crate-private component hook table.

use std::any::Any;
use std::fmt;
use std::str::FromStr;

use crate::relation::RelationEntry;
use crate::{decode_hex, ColumnSnap, Component, EcsError, Entity, ReflectReg, World, WorldSnap};

/// The persistent identity of a placed or saved entity, stable across sessions, saves and source
/// files where [`Entity`] is not. Each world indexes the guids its live entities hold, and
/// [`World::guid_entity`] finds the entity.
///
/// Immutable once inserted: give one with [`World::assign_guid`] (or `insert`), and change it
/// only by removing it first. `get_mut`, `&mut EntityGuid` in queries and `map_parallel` do not
/// build. 0 is reserved. Bit 63 set marks a runtime-minted guid; clear covers authored and
/// derived ones. The world never mints or renumbers a guid: callers bring them.
///
/// Its text form, and its reflected value, is 16 lowercase hex digits (`00000000000000ff`). It
/// stays text even if reflection gains an unsigned 64-bit value, so no JSON reader can round it.
///
/// ```
/// use euc_ecs::{EntityGuid, World, WorldDesc};
///
/// let mut world = World::new(WorldDesc::default());
/// let e = world.spawn();
/// world.assign_guid(e, EntityGuid(7))?;
/// assert!(world.assign_guid(e, EntityGuid(8)).is_err());
/// // To change identity, remove the old guid first.
/// world.remove::<EntityGuid>(e)?;
/// world.assign_guid(e, EntityGuid(8))?;
/// assert_eq!(world.guid_entity(EntityGuid(8)), Some(e));
/// # Ok::<(), euc_ecs::EcsError>(())
/// ```
///
/// Writing one in place does not build. Each `compile_fail` below is the same code as a line of
/// this example, which builds, with the mutable `Plain` swapped for `EntityGuid`; stable rustdoc
/// does not check a `compile_fail`'s error code, so this pairing is what keeps each one failing
/// for the immutability check and nothing else:
///
/// ```
/// # use euc_ecs::{Component, Query, World, WorldDesc};
/// #[derive(Clone)]
/// struct Plain(u64);
/// impl Component for Plain {}
/// fn rename(mut guids: Query<&mut Plain>) {}
/// let mut world = World::new(WorldDesc::default());
/// let e = world.spawn();
/// world.get_mut::<Plain>(e);
/// let _ = world.query::<&mut Plain>();
/// let _ = world.query::<Option<&mut Plain>>();
/// let jobs = euc_kernel::JobSystem::new(1);
/// world.map_parallel::<Plain, _>(&jobs, true, |guid| guid);
/// world.add_fn_system(rename).unwrap();
/// ```
///
/// ```compile_fail
/// # use euc_ecs::{EntityGuid, World, WorldDesc};
/// let mut world = World::new(WorldDesc::default());
/// let e = world.spawn();
/// world.get_mut::<EntityGuid>(e);
/// ```
///
/// ```compile_fail
/// # use euc_ecs::{EntityGuid, World, WorldDesc};
/// let mut world = World::new(WorldDesc::default());
/// let _ = world.query::<&mut EntityGuid>();
/// ```
///
/// ```compile_fail
/// # use euc_ecs::{EntityGuid, World, WorldDesc};
/// let mut world = World::new(WorldDesc::default());
/// let _ = world.query::<Option<&mut EntityGuid>>();
/// ```
///
/// ```compile_fail
/// # use euc_ecs::{EntityGuid, World, WorldDesc};
/// let mut world = World::new(WorldDesc::default());
/// let jobs = euc_kernel::JobSystem::new(1);
/// world.map_parallel::<EntityGuid, _>(&jobs, true, |guid| guid);
/// ```
///
/// ```compile_fail
/// # use euc_ecs::{EntityGuid, Query, World, WorldDesc};
/// fn rename(mut guids: Query<&mut EntityGuid>) {}
/// let mut world = World::new(WorldDesc::default());
/// world.add_fn_system(rename).unwrap();
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct EntityGuid(pub u64);

impl Component for EntityGuid {
    const MUTABLE: bool = false;
}

impl fmt::Display for EntityGuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl FromStr for EntityGuid {
    type Err = EcsError;

    /// Exactly 16 hex digits, either case. 0 is refused.
    fn from_str(text: &str) -> Result<Self, EcsError> {
        if text.len() != 16 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(EcsError::Reflect {
                component: GUID_COLUMN.to_string(),
                message: format!("`{text}` is not 16 hex digits"),
            });
        }
        let guid = u64::from_str_radix(text, 16).map_err(|err| EcsError::Reflect {
            component: GUID_COLUMN.to_string(),
            message: err.to_string(),
        })?;
        if guid == 0 {
            return Err(EcsError::ReservedGuid(0));
        }
        Ok(Self(guid))
    }
}

impl euc_reflect::Reflect for EntityGuid {
    fn type_name(&self) -> &'static str {
        GUID_COLUMN
    }
    fn type_info() -> &'static euc_reflect::TypeInfo {
        static INFO: euc_reflect::TypeInfo =
            euc_reflect::TypeInfo::leaf(GUID_COLUMN, euc_reflect::TypeKind::Primitive);
        &INFO
    }
    fn to_value(&self) -> euc_reflect::Value {
        euc_reflect::Value::Str(self.to_string())
    }
}

impl euc_reflect::FromReflect for EntityGuid {
    /// Exactly the text form: 16 lowercase hex digits. Assignment then refuses 0.
    fn from_value(value: &euc_reflect::Value) -> Result<Self, euc_reflect::ReflectError> {
        let bad = || euc_reflect::ReflectError::Type {
            name: GUID_COLUMN.to_string(),
            expected: "16 lowercase hex digits".to_string(),
            found: format!("{value:?}"),
        };
        match value {
            euc_reflect::Value::Str(text)
                if text.len() == 16
                    && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
            {
                u64::from_str_radix(text, 16).map(Self).map_err(|_| bad())
            }
            _ => Err(bad()),
        }
    }
}

/// The snapshot column and reflected name of [`EntityGuid`], reserved for it.
pub(crate) const GUID_COLUMN: &str = "EntityGuid";

/// What the world runs as a hooked component arrives on or leaves an entity, for the types whose
/// bookkeeping it owns (`EntityGuid`, the hierarchy and relation kinds). Keyed by `TypeId`; crate-private, so callers
/// never touch what the hooks maintain.
///
/// A replace runs `check`, then `on_remove` of the old value, the store, then `on_insert`. Hooks
/// never run hooks and never spawn or despawn.
#[derive(Clone, Copy)]
pub(crate) struct ComponentHooks {
    /// Before anything changes; may refuse. Sees the new value and reads any old one through
    /// `world.get`. Never mutates the world.
    pub(crate) check: Option<CheckHook>,
    /// After the value is stored.
    pub(crate) on_insert: Option<fn(&mut World, Entity)>,
    /// While the entity is alive and still holds the value: before a remove, before a despawn
    /// (each cascaded entity too) and before a replace.
    pub(crate) on_remove: Option<fn(&mut World, Entity)>,
    /// In the restore reset, before the restore's inserts rebuild the state.
    pub(crate) reset: Option<fn(&mut World)>,
    /// A game type's public hooks for a despawn (ECS-17), with the type's name, which orders
    /// the public entries: its `on_replace` then its `on_remove`. Set only on the entries
    /// [`World::hook_public`] adds, which have no other field set; `insert` and `remove` call
    /// the type's hooks directly.
    pub(crate) despawn: Option<(&'static str, DespawnHook)>,
    /// A relation kind's entry (ECS-13): set on `Relation<R>`'s and `Related<R>`'s entries,
    /// which hold the kind's name, policy and functions for the one ordered cascade.
    pub(crate) relation: Option<RelationEntry>,
}

/// A public type's despawn hook (ECS-17).
pub(crate) type DespawnHook = fn(&mut World, Entity);

/// A `check` hook: may refuse the new value, or say it is already there.
pub(crate) type CheckHook = fn(&World, Entity, &dyn Any) -> Result<HookVerdict, EcsError>;

/// What a `check` hook decides for a value it allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookVerdict {
    Store,
    /// Leave the world as it is: the value is already there.
    Skip,
}

pub(crate) const GUID_HOOKS: ComponentHooks = ComponentHooks {
    check: Some(guid_check),
    on_insert: Some(guid_on_insert),
    on_remove: Some(guid_on_remove),
    reset: Some(guid_reset),
    despawn: None,
    relation: None,
};

fn guid_check(world: &World, entity: Entity, value: &dyn Any) -> Result<HookVerdict, EcsError> {
    let guid = *value
        .downcast_ref::<EntityGuid>()
        .expect("the EntityGuid hook runs on EntityGuid");
    if guid.0 == 0 {
        return Err(EcsError::ReservedGuid(0));
    }
    if let Some(held) = world.get::<EntityGuid>(entity) {
        if *held == guid {
            // A re-applied source file or patch is not a change: no store, no change tick.
            return Ok(HookVerdict::Skip);
        }
        return Err(EcsError::GuidAlreadySet {
            entity: entity.to_bits(),
            guid: held.0,
        });
    }
    if let Some(holder) = world.guids.get(&guid.0) {
        return Err(EcsError::DuplicateGuid {
            guid: guid.0,
            holder: holder.to_bits(),
        });
    }
    Ok(HookVerdict::Store)
}

fn guid_on_insert(world: &mut World, entity: Entity) {
    let guid = *world
        .get::<EntityGuid>(entity)
        .expect("on_insert runs after the store");
    world.guids.insert(guid.0, entity);
}

fn guid_on_remove(world: &mut World, entity: Entity) {
    if world.guids.is_empty() {
        return;
    }
    if let Some(guid) = world.get::<EntityGuid>(entity).copied() {
        world.guids.remove(&guid.0);
    }
}

fn guid_reset(world: &mut World) {
    world.guids.clear();
}

/// `EntityGuid` read and written by name in every world, without registering it.
pub(crate) static GUID_REFLECT: ReflectReg = ReflectReg {
    name: GUID_COLUMN,
    info: euc_reflect::TypeRef::of(<EntityGuid as euc_reflect::Reflect>::type_info),
    get: |world, entity| {
        world
            .get::<EntityGuid>(entity)
            .map(euc_reflect::Reflect::to_value)
    },
    set: |world, entity, value| {
        let guid = <EntityGuid as euc_reflect::FromReflect>::from_value(value).map_err(|err| {
            EcsError::Reflect {
                component: GUID_COLUMN.to_string(),
                message: err.to_string(),
            }
        })?;
        world.insert(entity, guid)
    },
    remove: |world, entity| world.remove::<EntityGuid>(entity),
    stamp: |world, entity| world.component_stamp::<EntityGuid>(entity),
};

impl World {
    /// The live entity holding `guid`, if any.
    pub fn guid_entity(&self, guid: EntityGuid) -> Option<Entity> {
        let entity = *self.guids.get(&guid.0)?;
        debug_assert_eq!(self.get::<EntityGuid>(entity), Some(&guid));
        Some(entity)
    }

    /// Gives `entity` the persistent identity `guid`; the same as `insert`. Refused with
    /// [`EcsError::DuplicateGuid`] when another live entity holds `guid`, with
    /// [`EcsError::GuidAlreadySet`] when `entity` holds a different one (remove it first), and
    /// with [`EcsError::ReservedGuid`] for 0. Giving an entity the guid it holds changes nothing,
    /// not even its change tick. A deferred `Commands::insert` that is refused is dropped like
    /// every other deferred insert error.
    pub fn assign_guid(&mut self, entity: Entity, guid: EntityGuid) -> Result<(), EcsError> {
        self.insert(entity, guid)
    }

    /// Runs every remove hook for an entity about to be despawned, while it is alive and
    /// holds its components. Each hook does nothing where its component is absent. A game
    /// type's public hooks run first, in the table's order, so they see the guid index and
    /// the hierarchy as they were; then the engine's own (ECS-17).
    pub(crate) fn run_remove_hooks(&mut self, entity: Entity) {
        // By position, so a despawn allocates nothing. A public hook only queues commands
        // and an engine hook never adds or drops table entries, so the table cannot change.
        for at in 0..self.hooks.len() {
            let (ty, hook) = self.hooks[at];
            if let Some((_, despawn)) = hook.despawn
                && self.holds(entity, ty)
            {
                despawn(self, entity);
            }
        }
        for at in 0..self.hooks.len() {
            let (ty, hook) = self.hooks[at];
            if let Some(on_remove) = hook.on_remove
                && self.holds(entity, ty)
            {
                on_remove(self, entity);
            }
        }
    }

    /// Whether the live `entity` may hold a hooked type: false only when it holds none. Its
    /// table's answer is kept with the table until another type is hooked, so a despawn does
    /// not look every hooked type up (ECS-45).
    pub(crate) fn may_hold_hooked(&mut self, entity: Entity) -> bool {
        // A sparse component is not in the table's signature.
        if self
            .sparse_type_ids()
            .iter()
            .any(|ty| self.hook_for(*ty).is_some())
        {
            return true;
        }
        let Some(loc) = self.location[entity.index as usize] else {
            return true;
        };
        let at = loc.archetype as usize;
        match self.archetypes[at].hooked {
            Some((hooks, held)) if hooks == self.hooks.len() => held,
            _ => {
                let held = self
                    .hooks
                    .iter()
                    .any(|(ty, _)| self.archetypes[at].contains(*ty));
                self.archetypes[at].hooked = Some((self.hooks.len(), held));
                held
            }
        }
    }

    /// Adds `T`'s hooks to the table, after those registered before. `T` must be immutable,
    /// checked when this is built: an in-place write would skip the hooks, and `insert` and
    /// `remove` look a type up only when it is immutable.
    pub(crate) fn hook<T: Component>(&mut self, hooks: ComponentHooks) {
        const { assert!(!T::MUTABLE, "a hooked component must be immutable") };
        let ty = std::any::TypeId::of::<T>();
        debug_assert!(
            self.hook_for(ty).is_none(),
            "a component type is hooked once"
        );
        self.hooks.push((ty, hooks));
    }

    /// The hooks for component type `ty`, if it has any.
    #[inline]
    pub(crate) fn hook_for(&self, ty: std::any::TypeId) -> Option<ComponentHooks> {
        self.hooks
            .iter()
            .find(|(hooked, _)| *hooked == ty)
            .map(|(_, hook)| *hook)
    }

    /// Whether live `entity` holds a component of type `ty`, in table or sparse storage. The
    /// table check reads the location despawn has just read; the sparse map is searched only for
    /// a type stored sparse.
    #[inline]
    pub(crate) fn holds(&self, entity: Entity, ty: std::any::TypeId) -> bool {
        if let Some(loc) = self.location.get(entity.index as usize).copied().flatten()
            && self.archetypes[loc.archetype as usize].contains(ty)
        {
            return true;
        }
        self.sparse_type_ids().contains(&ty)
            && self
                .sparse
                .get(&ty)
                .is_some_and(|set| set.stamp(entity.index).is_some())
    }

    /// The built-in snapshot column, present only while a live entity holds a guid. Rows use the
    /// reflected binary codec as hex, like other reflected columns.
    pub(crate) fn guid_column(&self) -> Option<ColumnSnap> {
        if self.guids.is_empty() {
            return None;
        }
        let mut rows = vec![None; self.generations.len()];
        for (guid, entity) in &self.guids {
            let bytes = euc_reflect::to_binary(&euc_reflect::Reflect::to_value(&EntityGuid(*guid)));
            rows[entity.index as usize] =
                Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect());
        }
        Some(ColumnSnap {
            type_name: GUID_COLUMN.to_string(),
            rows,
        })
    }

    /// Decodes and checks a snapshot's guid column before the restore changes anything: a
    /// malformed row, a 0, a duplicate or a row past the entities refuses the whole restore.
    /// Gives the guids of live entities, in entity order.
    pub(crate) fn check_guid_column(
        &self,
        snap: &WorldSnap,
    ) -> Result<Vec<(Entity, EntityGuid)>, EcsError> {
        let Some(column) = snap.columns.iter().find(|c| c.type_name == GUID_COLUMN) else {
            return Ok(Vec::new());
        };
        let bad = |what: String| EcsError::Snapshot(format!("{GUID_COLUMN}: {what}"));
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for (index, row) in column.rows.iter().enumerate() {
            let Some(hex) = row else { continue };
            let generation = *snap
                .generations
                .get(index)
                .ok_or_else(|| bad("row past entities".into()))?;
            let bytes = decode_hex(hex).ok_or_else(|| bad("bad hex".into()))?;
            let value = euc_reflect::from_binary(&bytes).map_err(|err| bad(err.to_string()))?;
            let guid = <EntityGuid as euc_reflect::FromReflect>::from_value(&value)
                .map_err(|err| bad(err.to_string()))?;
            if guid.0 == 0 {
                return Err(EcsError::ReservedGuid(0));
            }
            if !seen.insert(guid.0) {
                return Err(bad(format!("guid {guid} appears twice")));
            }
            if snap.alive.get(index) == Some(&true) {
                out.push((
                    Entity {
                        index: index as u32,
                        generation,
                    },
                    guid,
                ));
            }
        }
        Ok(out)
    }

    /// Inserts checked guids after the restore reset, through the hook, rebuilding the index.
    pub(crate) fn restore_guids(
        &mut self,
        guids: Vec<(Entity, EntityGuid)>,
    ) -> Result<(), EcsError> {
        for (entity, guid) in guids {
            self.insert(entity, guid)?;
        }
        Ok(())
    }
}
