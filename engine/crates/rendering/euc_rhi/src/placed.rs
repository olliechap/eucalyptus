//! Placed resources, transient heaps, the aliasing rule and memory budgets (RHI-10b), shared by
//! every backend.
//!
//! The render graph places its transient resources in a [`TransientHeap`] at offsets it chooses,
//! so resources whose lifetimes do not overlap share memory. The RHI does not plan the overlap;
//! it checks the rule that makes it safe (module spec, Resource model): two placed resources
//! whose ranges overlap are never used in one submit without an aliasing barrier
//! ([`crate::Barrier::Aliasing`]) between the first one's last use and the second one's first.
//! A submit that breaks it is logged as [`crate::ValidationKind::Aliasing`] and still runs, as
//! every recording check does.
//!
//! [`AliasTracker`] is that check, with no backend in it: `wgpu`'s device and the native backends
//! keep one each, record [`AliasEvent`]s as lists use placed resources, and run
//! [`AliasTracker::check`] on each submit's events in order. On `wgpu` a placed resource is a
//! dedicated one (`wgpu` has no placement), so the memory is not shared there, but the offsets,
//! the heap's bounds and the rule are checked the same way, and a renderer that passes on `wgpu`
//! passes on a backend that does alias.

use std::collections::HashMap;

use crate::handle::handle_type;
use crate::{Buffer, HeapClass, RhiError, RhiValidationError, Texture, ValidationKind};

handle_type!(
    /// A block of device memory that placed resources share ([`crate::Device::create_transient_heap`]).
    TransientHeap
);

/// What `wgpu` reports as a placed resource's alignment, and rounds its size to: D3D12's
/// default placement alignment, which every native backend's requirements fit under for the
/// resources the render graph places (multisampled textures excepted, which a backend reports
/// itself).
pub const PLACEMENT_ALIGNMENT: u64 = 64 * 1024;

/// How much of a transient heap a resource takes and where it may start
/// ([`crate::Device::buffer_placement`], [`crate::Device::texture_placement`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Placement {
    pub size: u64,
    /// The offset is a multiple of this (a power of two).
    pub alignment: u64,
}

/// A placed buffer or texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Placed {
    Buffer(Buffer),
    Texture(Texture),
}

impl From<Buffer> for Placed {
    fn from(buffer: Buffer) -> Self {
        Placed::Buffer(buffer)
    }
}

impl From<Texture> for Placed {
    fn from(texture: Texture) -> Self {
        Placed::Texture(texture)
    }
}

/// One step of a submit, as the aliasing check sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AliasEvent {
    /// A command or barrier used the resource.
    Use(Placed),
    /// An aliasing barrier made the resource the one whose contents its memory holds.
    Activate(Placed),
}

#[derive(Clone, Copy, Debug)]
struct Range {
    heap: TransientHeap,
    start: u64,
    end: u64,
}

impl Range {
    fn overlaps(&self, other: &Range) -> bool {
        self.heap == other.heap && self.start < other.end && other.start < self.end
    }
}

/// Where each live placed resource sits, and the aliasing check over a submit.
#[derive(Default)]
pub struct AliasTracker {
    placed: HashMap<Placed, Range>,
}

impl AliasTracker {
    /// Records a resource placed at `offset` in `heap`, `size` bytes long.
    pub fn place(&mut self, resource: Placed, heap: TransientHeap, offset: u64, size: u64) {
        self.placed.insert(
            resource,
            Range {
                heap,
                start: offset,
                end: offset.saturating_add(size),
            },
        );
    }

    /// Forgets a destroyed resource. Returns its heap when it was placed.
    pub fn remove(&mut self, resource: Placed) -> Option<TransientHeap> {
        self.placed.remove(&resource).map(|range| range.heap)
    }

    pub fn is_placed(&self, resource: Placed) -> bool {
        self.placed.contains_key(&resource)
    }

    /// Live resources placed in `heap`.
    pub fn placed_in(&self, heap: TransientHeap) -> usize {
        self.placed.values().filter(|r| r.heap == heap).count()
    }

    /// Placed resources alive.
    pub fn len(&self) -> usize {
        self.placed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.placed.is_empty()
    }

    /// Whether two placed resources share bytes.
    pub fn overlap(&self, a: Placed, b: Placed) -> bool {
        match (self.placed.get(&a), self.placed.get(&b)) {
            (Some(a), Some(b)) => a.overlaps(b),
            _ => false,
        }
    }

    /// Walks one submit's events in order and calls `report(earlier, later)` for each pair of
    /// overlapping resources both used with no aliasing barrier making `later` active between
    /// them. Each pair is reported once; after a report `later` counts as active, so one missing
    /// barrier is one error. Events of resources no longer placed are skipped.
    pub fn check(&self, events: &[AliasEvent], mut report: impl FnMut(Placed, Placed)) {
        // The resources used or activated so far in this submit whose memory nothing has
        // handed to another resource since. Short: a submit touches a few transients.
        let mut live: Vec<(Placed, Range)> = Vec::new();
        for event in events {
            let (resource, activate) = match *event {
                AliasEvent::Use(r) => (r, false),
                AliasEvent::Activate(r) => (r, true),
            };
            let Some(range) = self.placed.get(&resource).copied() else {
                continue;
            };
            if live.iter().any(|(r, _)| *r == resource) {
                continue;
            }
            if !activate {
                for (other, other_range) in &live {
                    if other_range.overlaps(&range) {
                        report(*other, resource);
                    }
                }
            }
            live.retain(|(_, other)| !other.overlaps(&range));
            live.push((resource, range));
        }
    }
}

/// What one class of GPU memory may hold and holds now ([`crate::Device::memory_budget`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RhiMemoryBudget {
    pub class: HeapClass,
    /// What the driver says this process may use (its heap's size where it says nothing), in
    /// bytes; 0 when unknown.
    pub budget: u64,
    /// What this device holds there now, in bytes: on a native backend the memory it took
    /// from the driver (blocks, dedicated allocations, transient heaps), on `wgpu` the sizes in
    /// its own tables.
    pub used: u64,
    /// How scattered the free bytes of the backend's own memory blocks are: 0 when free memory
    /// is one range (or the backend does not sub-allocate), towards 1 as it splinters.
    pub fragmentation: f32,
}

/// An `Aliasing` validation error (RHI-10b).
pub(crate) fn aliasing_error(message: String) -> RhiError {
    RhiError::Validation(RhiValidationError::new(ValidationKind::Aliasing, message))
}

/// The `wgpu` placement of a resource of `size` bytes.
pub(crate) fn placement_of(size: u64) -> Result<Placement, RhiError> {
    let size = size
        .checked_next_multiple_of(crate::PLACEMENT_ALIGNMENT)
        .ok_or_else(|| aliasing_error(format!("a resource of {size} bytes cannot be placed")))?;
    Ok(Placement {
        size,
        alignment: crate::PLACEMENT_ALIGNMENT,
    })
}

/// Whether a resource with `placement` fits at `offset` in a heap of `heap_size` bytes, every
/// backend's rule (RHI-10b): the offset is a multiple of the alignment and the resource ends
/// inside the heap.
pub fn check_placement(
    heap_size: u64,
    offset: u64,
    placement: Placement,
    label: &str,
) -> Result<(), RhiError> {
    if !offset.is_multiple_of(placement.alignment.max(1)) {
        return Err(aliasing_error(format!(
            "{label} placed at {offset}, which is not a multiple of its alignment {}",
            placement.alignment
        )));
    }
    if offset
        .checked_add(placement.size)
        .is_none_or(|end| end > heap_size)
    {
        return Err(aliasing_error(format!(
            "{label} ({} bytes) placed at {offset} overruns a {heap_size}-byte heap",
            placement.size
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::handle::RawHandle;

    use super::*;

    fn tex(index: u32) -> Placed {
        Placed::Texture(Texture::from_raw(RawHandle {
            index,
            generation: 1,
        }))
    }

    fn heap(index: u32) -> TransientHeap {
        TransientHeap::from_raw(RawHandle {
            index,
            generation: 1,
        })
    }

    fn reported(tracker: &AliasTracker, events: &[AliasEvent]) -> Vec<(Placed, Placed)> {
        let mut out = Vec::new();
        tracker.check(events, |a, b| out.push((a, b)));
        out
    }

    #[test]
    fn overlapping_uses_need_a_barrier_between_them() {
        let mut tracker = AliasTracker::default();
        tracker.place(tex(0), heap(0), 0, 1024);
        tracker.place(tex(1), heap(0), 512, 1024);
        tracker.place(tex(2), heap(0), 2048, 1024);
        tracker.place(tex(3), heap(1), 0, 1024);
        use AliasEvent::{Activate, Use};
        assert_eq!(
            reported(&tracker, &[Use(tex(0)), Use(tex(1))]),
            [(tex(0), tex(1))]
        );
        assert!(reported(&tracker, &[Use(tex(0)), Activate(tex(1)), Use(tex(1))]).is_empty());
        assert!(
            reported(&tracker, &[Use(tex(0)), Use(tex(2)), Use(tex(3))]).is_empty(),
            "disjoint ranges and other heaps never alias"
        );
        assert_eq!(
            reported(
                &tracker,
                &[Use(tex(0)), Use(tex(1)), Use(tex(1)), Use(tex(0))]
            ),
            [(tex(0), tex(1)), (tex(1), tex(0))],
            "one report per missing barrier"
        );
        tracker.remove(tex(1));
        assert!(reported(&tracker, &[Use(tex(0)), Use(tex(1))]).is_empty());
        assert_eq!(tracker.placed_in(heap(0)), 2);
    }
}
