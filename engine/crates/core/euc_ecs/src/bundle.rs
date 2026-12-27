//! Bundles: several components inserted together, in one archetype move (ECS-41).
//!
//! [`World::insert_bundle`] leaves the world exactly as inserting each component in the tuple's
//! order would. Neighbouring components nothing can observe between (table components without
//! hooks) form a run, and a run's values go straight into their columns of its final table.
//! Any other component is stored by [`World::insert`] at its place in the order, so its hooks
//! see the components before it stored and those after it not.
//!
//! A run's plan (its final table and its values' columns) is kept in the table the entity
//! starts in. The first insert walks the tables the single inserts would, so the tables, their
//! order (which queries iterate in) and the edges are the same ones.
//!
//! [`SpawnCommands::spawn_batch`](crate::SpawnCommands::spawn_batch) stores many bundles of one
//! type on new entities (ECS-46). Where the whole bundle is one run, the plan is looked up and
//! each column found and reserved once for all of them.

use std::any::TypeId;
use std::ops::Range;

use crate::storage::{BundlePlan, PlanSlot, Slot};
use crate::{Component, EcsError, Entity, World};

/// Components inserted together: a tuple of 1 to 12 [`Component`]s, stored in the tuple's order.
/// A type named twice is stored twice, the later value last. See [`World::insert_bundle`].
pub trait Bundle: sealed::Store + Send + 'static {}

pub(crate) mod sealed {
    use super::{EcsError, Entity, PlanSlot, Slot, World};

    pub trait Store: Sized {
        /// How many components it has.
        const PARTS: usize;
        /// Inserts every component in order. After a refusal the rest are dropped, or, with
        /// `keep_going`, still inserted; the first refusal is returned.
        fn store(self, world: &mut World, entity: Entity, keep_going: bool)
            -> Result<(), EcsError>;

        /// Moves every bundle of `rows` to the end of its columns.
        fn push_rows(rows: impl Iterator<Item = Self>, into: Columns<'_>);
    }

    /// Where [`Store::push_rows`] puts `count` bundles, added and changed at `stamp`: `plan` has
    /// the column in `slots` of each component, all of them different.
    pub struct Columns<'a> {
        pub(crate) slots: &'a mut [Slot],
        pub(crate) plan: &'a [PlanSlot],
        pub(crate) count: usize,
        pub(crate) stamp: u32,
    }
}

/// One component of a bundle, `None` once stored.
pub(crate) trait Part {
    fn ty(&self) -> TypeId;
    /// Whether an insert of the type goes to a table column and runs no hook. Settled for a
    /// world by the type's first store: hook entries for a type without public hooks are there
    /// from the start or are a relation kind's, and a type in a table never turns sparse.
    fn plain(&self, world: &World) -> bool;
    /// The table a row of `from` goes to when it gains the type.
    fn table_after(&self, world: &mut World, from: usize) -> usize;
    fn insert(&mut self, world: &mut World, entity: Entity) -> Result<(), EcsError>;
    /// Moves the value to the end of its column, added and changed at `stamp`.
    fn push(&mut self, slot: &mut Slot, stamp: u32);
    /// Swaps the value with the one at `row`, changed at `stamp`.
    fn swap(&mut self, slot: &mut Slot, row: usize, stamp: u32);
    /// Drops the value held.
    fn clear(&mut self);
}

impl<T: Component> Part for Option<T> {
    fn ty(&self) -> TypeId {
        TypeId::of::<T>()
    }

    fn plain(&self, world: &World) -> bool {
        !T::HOOKED
            && (T::MUTABLE
                || (T::RELATION.is_none() && world.hook_for(TypeId::of::<T>()).is_none()))
            && !world.is_sparse::<T>()
    }

    fn table_after(&self, world: &mut World, from: usize) -> usize {
        let ty = TypeId::of::<T>();
        if world.archetypes[from].contains(ty) {
            return from;
        }
        match world.archetypes[from].added_to(ty) {
            Some(to) => to,
            None => world.first_move_with::<T>(from),
        }
    }

    fn insert(&mut self, world: &mut World, entity: Entity) -> Result<(), EcsError> {
        match self.take() {
            Some(value) => world.insert(entity, value),
            None => Ok(()),
        }
    }

    fn push(&mut self, slot: &mut Slot, stamp: u32) {
        slot.push(self.take().expect("stored once"), stamp);
    }

    fn swap(&mut self, slot: &mut Slot, row: usize, stamp: u32) {
        slot.swap(row, self.as_mut().expect("stored once"), stamp);
    }

    fn clear(&mut self) {
        *self = None;
    }
}

macro_rules! bundle {
    ($($part:ident $value:ident),+) => {
        impl<$($part: Component),+> Bundle for ($($part,)+) {}

        impl<$($part: Component),+> sealed::Store for ($($part,)+) {
            const PARTS: usize = [$(stringify!($part)),+].len();

            #[allow(non_snake_case)]
            fn store(
                self,
                world: &mut World,
                entity: Entity,
                keep_going: bool,
            ) -> Result<(), EcsError> {
                let ($($part,)+) = self;
                $(let mut $part = Some($part);)+
                let mut parts = [$(&mut $part as &mut dyn Part),+];
                world.insert_parts(entity, TypeId::of::<Self>(), &mut parts, keep_going)
            }

            #[allow(non_snake_case)]
            fn push_rows(rows: impl Iterator<Item = Self>, into: sealed::Columns<'_>) {
                let mut at = [$({ let _ = stringify!($part); 0 }),+];
                for (at, slot) in at.iter_mut().zip(into.plan) {
                    *at = slot.at as usize;
                }
                let columns = into.slots.get_disjoint_mut(at).expect("a run names each type once");
                let [$($part),+] = columns;
                $(let $part = $part.grow::<$part>(into.count, into.stamp);)+
                for ($($value,)+) in rows {
                    $($part.push($value);)+
                }
            }
        }
    };
}

bundle!(A a);
bundle!(A a, B b);
bundle!(A a, B b, C c);
bundle!(A a, B b, C c, D d);
bundle!(A a, B b, C c, D d, E e);
bundle!(A a, B b, C c, D d, E e, F f);
bundle!(A a, B b, C c, D d, E e, F f, G g);
bundle!(A a, B b, C c, D d, E e, F f, G g, H h);
bundle!(A a, B b, C c, D d, E e, F f, G g, H h, I i);
bundle!(A a, B b, C c, D d, E e, F f, G g, H h, I i, J j);
bundle!(A a, B b, C c, D d, E e, F f, G g, H h, I i, J j, K k);
bundle!(A a, B b, C c, D d, E e, F f, G g, H h, I i, J j, K k, L l);

impl World {
    /// Inserts every component of `bundle`, a tuple of 1 to 12, on `entity`. The world ends as
    /// after [`Self::insert`] of each in the tuple's order, stopping at the first refusal:
    /// the same hooks in the same order seeing the same values, the same change ticks and the
    /// same tables. What was stored before a refusal stays; the rest is dropped.
    ///
    /// Neighbouring table components without hooks are stored in one archetype move, so put
    /// sparse and hooked components, [`ChildOf`](crate::ChildOf),
    /// [`EntityGuid`](crate::EntityGuid) and relations at the start or the end. The one
    /// difference: values such a run replaces are dropped once the whole run is stored.
    ///
    /// ```
    /// use euc_ecs::{Component, World, WorldDesc};
    /// struct Health(u32);
    /// impl Component for Health {}
    /// struct Speed(f32);
    /// impl Component for Speed {}
    /// let mut world = World::new(WorldDesc::default());
    /// let e = world.spawn();
    /// world.insert_bundle(e, (Health(10), Speed(1.5)))?;
    /// assert_eq!(world.get::<Health>(e).unwrap().0, 10);
    /// # Ok::<(), euc_ecs::EcsError>(())
    /// ```
    pub fn insert_bundle<B: Bundle>(&mut self, entity: Entity, bundle: B) -> Result<(), EcsError> {
        bundle.store(self, entity, false)
    }

    /// Inserts each of `bundles` on the entity at its place in `entities`, as
    /// `Commands::insert_bundle` for each in turn does: the world ends the same (ECS-46). The
    /// entities are all different.
    pub(crate) fn insert_batch<B: Bundle>(&mut self, entities: &[Entity], bundles: Vec<B>) {
        debug_assert_eq!(entities.len(), bundles.len());
        let mut bundles = bundles.into_iter();
        let mut left = entities;
        while let Some((&entity, rest)) = left.split_first() {
            let stored = self.push_batch(left, &mut bundles);
            left = &left[stored..];
            if stored == 0 {
                // The first one makes the plan the rest go by; and any one a batch cannot take.
                if let Some(bundle) = bundles.next() {
                    let _ = bundle.store(self, entity, true);
                }
                left = rest;
            }
        }
    }

    /// Stores as many of `bundles` as it can in one go, on the first of `entities`: those alive
    /// in the table without columns, when there is a plan that puts the whole bundle on a row of it
    /// in one run. Nothing can observe a run between its rows, so all the rows go over first and
    /// then the values. Returns how many it stored.
    fn push_batch<B: Bundle>(
        &mut self,
        entities: &[Entity],
        bundles: &mut std::vec::IntoIter<B>,
    ) -> usize {
        self.flush_reserved();
        let alive_at = |world: &Self, entity| world.loc(entity).filter(|_| world.is_alive(entity));
        let Some(first) = alive_at(self, entities[0]) else {
            return 0;
        };
        let from = first.archetype as usize;
        let table = &self.archetypes[from];
        let Ok(at) = table.plan_at((TypeId::of::<B>(), 0)) else {
            return 0;
        };
        let (to, end, _) = table.plan_target(at);
        if end < B::PARTS || to == from || !table.signature.is_empty() {
            return 0;
        }
        let count = entities
            .iter()
            .take_while(|&&entity| {
                alive_at(self, entity).is_some_and(|loc| loc.archetype == first.archetype)
            })
            .count();
        let stamp = self.stamp_now();
        self.archetypes[to].entities.reserve(count);
        for &entity in &entities[..count] {
            let loc = self.loc(entity).expect("counted above");
            let (source, target) = self.two_tables(from, to);
            let (swapped, row) = source.move_entity(loc.row as usize, target);
            self.moved_row(entity, loc, swapped, to, row);
        }
        let (source, target) = self.two_tables(from, to);
        let into = sealed::Columns {
            slots: target.parts_mut().1,
            plan: source.plan_slots(at),
            count,
            stamp,
        };
        B::push_rows(bundles.take(count), into);
        count
    }

    /// `parts` of the bundle type `bundle`, run by run.
    fn insert_parts(
        &mut self,
        entity: Entity,
        bundle: TypeId,
        parts: &mut [&mut dyn Part],
        keep_going: bool,
    ) -> Result<(), EcsError> {
        let mut outcome = Ok(());
        let mut first = 0;
        while first < parts.len() {
            // As at the start of each `insert`.
            self.flush_reserved();
            // Looked up for each run: a hook's commands may have moved or despawned the entity.
            let loc = self.loc(entity).filter(|_| self.is_alive(entity));
            let planned = loc.map(|loc| {
                let from = loc.archetype as usize;
                let key = (bundle, first as u8);
                let at = match self.archetypes[from].plan_at(key) {
                    Ok(at) => at,
                    Err(_) => self.plan_run(from, key, parts),
                };
                let (to, end, replaces) = self.archetypes[from].plan_target(at);
                (loc, from, at, to, end, replaces)
            });
            // A dead entity's insert is refused as `insert` refuses it.
            let Some((loc, from, at, to, end, replaces)) = planned.filter(|run| run.4 > first)
            else {
                let stored = parts[first].insert(self, entity);
                first += 1;
                if stored.is_err() {
                    if !keep_going {
                        return stored;
                    }
                    outcome = outcome.and(stored);
                }
                continue;
            };
            let run = &mut parts[first..end];
            let stamp = self.stamp_now();
            if to == from {
                self.archetypes[from].write_run(at, loc.row as usize, run, stamp);
            } else {
                let (source, target) = self.two_tables(from, to);
                let (swapped, row) = source.move_row_run(at, loc.row as usize, target, run, stamp);
                self.moved_row(entity, loc, swapped, to, row);
            }
            // Last: the replaced values, whose `Drop` may panic, once the row is whole.
            if replaces {
                for part in run {
                    part.clear();
                }
            }
            first = end;
        }
        outcome
    }

    /// Plans the run that starts at part `key.1` for a row of table `from`, walking the tables
    /// the single inserts would. An empty run means the part is inserted on its own.
    #[cold]
    #[inline(never)]
    fn plan_run(&mut self, from: usize, key: (TypeId, u8), parts: &[&mut dyn Part]) -> usize {
        let first = usize::from(key.1);
        let run = self.run_from(first, parts);
        let mut to = from;
        for part in &parts[run.clone()] {
            to = part.table_after(self, to);
        }
        let held = |ty| self.archetypes[from].contains(ty);
        let slots: Box<[PlanSlot]> = parts[run.clone()]
            .iter()
            .map(|part| PlanSlot {
                at: self.archetypes[to].slot_index(part.ty()) as u32,
                held: held(part.ty()),
            })
            .collect();
        let plan = BundlePlan {
            key,
            to: to as u32,
            end: run.end as u8,
            replaces: slots.iter().any(|slot| slot.held),
            slots,
        };
        self.archetypes[from].keep_plan(plan)
    }

    /// The longest run of plain parts from `first`, each type once.
    fn run_from(&self, first: usize, parts: &[&mut dyn Part]) -> Range<usize> {
        let mut end = first;
        while end < parts.len()
            && parts[end].plain(self)
            && !parts[first..end]
                .iter()
                .any(|part| part.ty() == parts[end].ty())
        {
            end += 1;
        }
        first..end
    }
}
