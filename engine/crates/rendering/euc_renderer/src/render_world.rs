//! The render world (REND-03): what extraction copied out of the ECS for the frame.
//!
//! [`crate::Renderer::extract`] clears it and runs every enabled feature's
//! [`crate::RenderFeature::extract`], the only hook that sees the ECS `World`. Each feature
//! writes owned records into its own typed slot; `prepare` and `build` read them back through
//! [`crate::PrepareContext::render_world`] and [`crate::BuildContext::render_world`]. Nothing in
//! a slot borrows the `World`, so the main world can move on to the next tick while the frame
//! renders (KERN-12). The slots stay until the next extract, so a frame rendered without one
//! reuses the last.

use std::any::{Any, TypeId};
use std::collections::HashMap;

/// Owned per-feature records for one frame, one value per type.
#[derive(Default)]
pub struct RenderWorld {
    slots: HashMap<TypeId, Box<dyn Any + Send>>,
}

impl RenderWorld {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores `value` in its type's slot, returning what was there.
    pub fn insert<T: Send + 'static>(&mut self, value: T) -> Option<T> {
        self.slots
            .insert(TypeId::of::<T>(), Box::new(value))
            .and_then(|old| old.downcast().ok().map(|b| *b))
    }

    pub fn get<T: Send + 'static>(&self) -> Option<&T> {
        self.slots.get(&TypeId::of::<T>())?.downcast_ref()
    }

    pub fn get_mut<T: Send + 'static>(&mut self) -> Option<&mut T> {
        self.slots.get_mut(&TypeId::of::<T>())?.downcast_mut()
    }

    /// The slot of `T`, made with `Default` if empty: for features that add to it record by
    /// record.
    pub fn get_or_default<T: Send + Default + 'static>(&mut self) -> &mut T {
        self.slots
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut()
            .expect("slots are keyed by their type")
    }

    pub fn remove<T: Send + 'static>(&mut self) -> Option<T> {
        self.slots
            .remove(&TypeId::of::<T>())
            .and_then(|old| old.downcast().ok().map(|b| *b))
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn clear(&mut self) {
        self.slots.clear();
    }
}

impl std::fmt::Debug for RenderWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderWorld")
            .field("slots", &self.slots.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, PartialEq)]
    struct Lights(Vec<u32>);

    #[test]
    fn slots_are_typed() {
        let mut world = RenderWorld::new();
        assert!(world.insert(Lights(vec![1])).is_none());
        world.insert(7_u64);
        assert_eq!(world.get::<Lights>(), Some(&Lights(vec![1])));
        assert_eq!(world.insert(Lights(vec![2])), Some(Lights(vec![1])));
        world.get_or_default::<Lights>().0.push(3);
        assert_eq!(world.get::<Lights>().unwrap().0, [2, 3]);
        assert_eq!(world.get::<u64>(), Some(&7));
        assert!(world.get::<u32>().is_none());
        assert_eq!(world.remove::<u64>(), Some(7));
        assert_eq!(world.len(), 1);
        world.clear();
        assert!(world.is_empty());
    }
}
