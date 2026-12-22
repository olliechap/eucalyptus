//! Public component hooks (ECS-17): a game type's `on_add`, `on_insert`, `on_replace` and
//! `on_remove`, on the same table as the engine's own hooks (ECS-09).
//!
//! The rules, which the module spec's Component hooks section states for users:
//!
//! - A type opts in with `const HOOKED: bool = true`; without it the hook functions never run
//!   and its `insert` and `remove` pay nothing (the check is a constant, settled at compile
//!   time), so unhooked types cost what they did before.
//! - Hooks are infallible. Refusing a value stays an engine-internal `check`.
//! - A hook sees the world read-only and queues structural changes on its [`Commands`]. So a
//!   hook never runs inside another hook: the commands apply after the outermost `insert`,
//!   `remove` or `despawn` that ran it returns, in the order they were queued, and hooks those
//!   commands trigger queue theirs behind them.
//! - Order. An insert of a type the entity lacks runs `on_add` then `on_insert`; a replace runs
//!   `on_replace` (old value still stored), then stores, then `on_insert`. A remove runs
//!   `on_replace` then `on_remove`, both while the value is still stored. A despawn runs, for
//!   the entity and then each child in the cascade, every public type's `on_replace` and
//!   `on_remove` first, the types in the order of their `std::any::type_name`, then the
//!   engine's own remove hooks, so a game hook sees the guid index and the hierarchy intact.
//! - Writes in place (`get_mut`, `&mut T` in queries) run no hooks.
//! - A snapshot restore runs no public hooks: the restored world is the state the snapshot
//!   held, and a hook's derived state is kept in components or rebuilt by the game. A
//!   `RollbackSet` refuses a hooked type, because a column restore runs no hooks either.

use std::any::TypeId;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

use crate::guid::ComponentHooks;
use crate::{CommandBuffer, Commands, Component, ComponentId, EcsError, Entity, World};

/// What a public component hook is given: the entity, the component's id in this world, a
/// read-only view of the world and [`Commands`] for structural changes, which apply once the
/// operation that ran the hook has finished.
///
/// The world is read-only, so a structural change made directly in a hook does not build:
///
/// ```compile_fail,E0596
/// use euc_ecs::{Component, HookContext};
/// struct Health(u32);
/// struct Alive;
/// impl Component for Alive {}
/// impl Component for Health {
///     const HOOKED: bool = true;
///     fn on_add(ctx: HookContext<'_>) {
///         ctx.world.insert(ctx.entity, Alive).unwrap();
///     }
/// }
/// ```
///
/// Queued through its commands, the same change builds and runs:
///
/// ```
/// use euc_ecs::{Component, HookContext, World, WorldDesc};
/// struct Health(u32);
/// struct Alive;
/// impl Component for Alive {}
/// impl Component for Health {
///     const HOOKED: bool = true;
///     fn on_add(mut ctx: HookContext<'_>) {
///         ctx.commands.insert(ctx.entity, Alive);
///     }
/// }
/// let mut world = World::new(WorldDesc::default());
/// let e = world.spawn();
/// world.insert(e, Health(10))?;
/// assert!(world.get::<Alive>(e).is_some());
/// # Ok::<(), euc_ecs::EcsError>(())
/// ```
pub struct HookContext<'w> {
    pub entity: Entity,
    /// The id the component is registered under in this world, or `None` when it was stored
    /// without being registered. Ids are per world (registration order).
    pub component: Option<ComponentId>,
    pub world: &'w World,
    pub commands: Commands<'w, 'w>,
}

/// One of a type's four public hooks.
type PublicHook = fn(HookContext<'_>);

/// The table entry [`World::hook_public`] adds for `T`: only the despawn hook is set.
fn public_entry<T: Component>() -> ComponentHooks {
    ComponentHooks {
        check: None,
        on_insert: None,
        on_remove: None,
        reset: None,
        despawn: Some((std::any::type_name::<T>(), despawn_hooks::<T>)),
        relation: None,
    }
}

/// `T`'s hooks for a despawn: `on_replace`, then `on_remove`.
fn despawn_hooks<T: Component>(world: &mut World, entity: Entity) {
    world.call_hook::<T>(entity, T::on_replace);
    world.call_hook::<T>(entity, T::on_remove);
}

impl World {
    /// Adds `T`'s public hooks to the table if they are not there yet: after the engine's
    /// entries, among the public ones in `type_name` order, so a despawn runs them in an order
    /// that does not depend on which type this world met first (a restored world runs them as
    /// the world it was taken from did).
    fn hook_public<T: Component>(&mut self) {
        let ty = TypeId::of::<T>();
        if self.hooks.iter().any(|(hooked, _)| *hooked == ty) {
            return;
        }
        let name = std::any::type_name::<T>();
        let at = self
            .hooks
            .iter()
            .position(|(_, hook)| hook.despawn.is_some_and(|(other, _)| other > name))
            .unwrap_or(self.hooks.len());
        self.hooks.insert(at, (ty, public_entry::<T>()));
    }

    /// Runs one of `T`'s hooks on `entity` unless a restore has muted them. The commands it
    /// queues join the world's hook commands.
    pub(crate) fn call_hook<T: Component>(&mut self, entity: Entity, hook: PublicHook) {
        if self.hooks_muted {
            return;
        }
        let mut buffer = std::mem::take(&mut self.hook_commands);
        let component = self.component_id_of::<T>();
        hook(HookContext {
            entity,
            component,
            world: &*self,
            commands: Commands::over(&mut buffer),
        });
        self.hook_commands = buffer;
    }

    /// [`Self::insert`] for a type with public hooks.
    #[inline(never)]
    pub(crate) fn insert_public<T: Component>(
        &mut self,
        entity: Entity,
        component: T,
    ) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        self.hook_public::<T>();
        let held = self.get::<T>(entity).is_some();
        if held {
            self.call_hook::<T>(entity, T::on_replace);
        }
        // The entity is alive and hooks cannot despawn it, so the store cannot fail.
        self.insert_inner(entity, component)?;
        if !held {
            self.call_hook::<T>(entity, T::on_add);
        }
        self.call_hook::<T>(entity, T::on_insert);
        self.flush_hook_commands();
        Ok(())
    }

    /// [`Self::remove`] for a type with public hooks.
    #[inline(never)]
    pub(crate) fn remove_public<T: Component>(&mut self, entity: Entity) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        if self.get::<T>(entity).is_some() {
            self.hook_public::<T>();
            self.call_hook::<T>(entity, T::on_replace);
            self.call_hook::<T>(entity, T::on_remove);
        }
        self.remove_inner::<T>(entity)?;
        self.flush_hook_commands();
        Ok(())
    }

    /// Applies the commands hooks queued, and those their own hooks queue, until none are
    /// left. Called after every public operation that can run a hook; inside the flush the
    /// nested operations leave the queue to it, so the commands apply in queue order.
    #[inline]
    pub(crate) fn flush_hook_commands(&mut self) {
        if !self.flushing_hooks && !self.hook_commands.is_empty() {
            self.apply_hook_commands();
        }
    }

    #[inline(never)]
    fn apply_hook_commands(&mut self) {
        self.flushing_hooks = true;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            while !self.hook_commands.is_empty() {
                std::mem::take(&mut self.hook_commands).apply(self);
            }
        }));
        self.flushing_hooks = false;
        if let Err(payload) = outcome {
            // What the panicking command's hooks queued is dropped with it.
            self.hook_commands = CommandBuffer::new();
            resume_unwind(payload);
        }
    }

    /// Runs `apply` with public hooks muted (a snapshot restore's inserts).
    pub(crate) fn with_hooks_muted<R>(&mut self, apply: impl FnOnce(&mut Self) -> R) -> R {
        let was = std::mem::replace(&mut self.hooks_muted, true);
        let outcome = catch_unwind(AssertUnwindSafe(|| apply(self)));
        self.hooks_muted = was;
        outcome.unwrap_or_else(|payload| resume_unwind(payload))
    }

    /// How many entries the hook table holds: the engine's three, plus one for each hooked
    /// game type this world has stored.
    #[cfg(test)]
    pub(crate) fn hook_entries(&self) -> usize {
        self.hooks.len()
    }
}
