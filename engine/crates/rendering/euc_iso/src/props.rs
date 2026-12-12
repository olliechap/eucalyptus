//! Props by chunk for a scenery source that grows (ISO-41).
//!
//! [`ChunkCache::update`]'s `scenery` closure is asked for one chunk's primitives when the
//! chunk is baked, and not again until it is invalidated. A world laid out as the player walks
//! (streamed regions) adds and drops props after chunks near them may have baked. A
//! [`ChunkProps`] keeps the game's props by the chunk their ground point is in, grouped by the
//! region that added them: the scenery closure reads [`ChunkProps::in_chunk`], and the chunks a
//! region's props touch are marked changed when the region is added or removed, for
//! [`ChunkProps::invalidate_changed`] to drop from the cache. What a prop is stays the game's
//! (`T`); this only indexes it.

use std::collections::{BTreeMap, BTreeSet};

use euc_math::Vec2;

use crate::{ChunkCache, ChunkKey};

/// A region key: a streamed region's, or any key the game adds and drops props by.
type Region = (i32, i32);

/// The game's props by chunk, each owned by a region key (a streamed region, or any key the
/// game uses to add and drop props together).
#[derive(Clone, Debug)]
pub struct ChunkProps<T> {
    chunk_size: f32,
    /// Props in each chunk, in the order they were added, with the region that owns each.
    by_chunk: BTreeMap<ChunkKey, Vec<(Region, T)>>,
    /// The chunks each region has props in.
    by_region: BTreeMap<(i32, i32), BTreeSet<ChunkKey>>,
    /// Chunks whose props changed since the last [`ChunkProps::take_changed`].
    changed: BTreeSet<ChunkKey>,
    len: usize,
}

impl<T> ChunkProps<T> {
    /// An index for chunks of `chunk_size` metres: the chunk cache's
    /// ([`ChunkCache::chunk_size`]). A size that is not positive and finite counts as 1, as the
    /// cache counts it.
    pub fn new(chunk_size: f32) -> Self {
        Self {
            chunk_size: if chunk_size.is_finite() && chunk_size > 0.0 {
                chunk_size
            } else {
                1.0
            },
            by_chunk: BTreeMap::new(),
            by_region: BTreeMap::new(),
            changed: BTreeSet::new(),
            len: 0,
        }
    }

    /// An index whose chunks are `cache`'s.
    pub fn for_cache(cache: &ChunkCache) -> Self {
        Self::new(cache.chunk_size())
    }

    pub fn chunk_size(&self) -> f32 {
        self.chunk_size
    }

    /// The chunk holding ground point `at`, as [`ChunkCache::chunk_of`] finds it.
    pub fn chunk_of(&self, at: Vec2) -> ChunkKey {
        ChunkKey {
            x: (at.x / self.chunk_size).floor() as i32,
            y: (at.y / self.chunk_size).floor() as i32,
        }
    }

    /// Adds a prop standing at ground point `at`, owned by `region`, and marks its chunk
    /// changed. Returns the chunk it is listed under. A prop belongs to that one chunk, as
    /// every primitive of the cache belongs to one: the chunk's raster covers all its pixels.
    pub fn add(&mut self, region: (i32, i32), at: Vec2, prop: T) -> ChunkKey {
        let key = self.chunk_of(at);
        self.by_chunk.entry(key).or_default().push((region, prop));
        self.by_region.entry(region).or_default().insert(key);
        self.changed.insert(key);
        self.len += 1;
        key
    }

    /// Removes every prop `region` added, marks their chunks changed, and returns how many.
    pub fn remove_region(&mut self, region: (i32, i32)) -> usize {
        let Some(chunks) = self.by_region.remove(&region) else {
            return 0;
        };
        let mut removed = 0;
        for key in chunks {
            if let Some(list) = self.by_chunk.get_mut(&key) {
                let before = list.len();
                list.retain(|(owner, _)| *owner != region);
                removed += before - list.len();
                if list.is_empty() {
                    self.by_chunk.remove(&key);
                }
            }
            self.changed.insert(key);
        }
        self.len -= removed;
        removed
    }

    /// The props in a chunk, in the order they were added: what a scenery closure draws.
    pub fn in_chunk(&self, key: ChunkKey) -> impl Iterator<Item = &T> + '_ {
        self.by_chunk
            .get(&key)
            .into_iter()
            .flat_map(|list| list.iter().map(|(_, prop)| prop))
    }

    /// The props in a chunk with the region that owns each.
    pub fn in_chunk_with_region(&self, key: ChunkKey) -> impl Iterator<Item = ((i32, i32), &T)> {
        self.by_chunk
            .get(&key)
            .into_iter()
            .flat_map(|list| list.iter().map(|(region, prop)| (*region, prop)))
    }

    /// True when `region` has props here.
    pub fn has_region(&self, region: (i32, i32)) -> bool {
        self.by_region.contains_key(&region)
    }

    /// How many props the index holds.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The chunks whose props changed since the last call, in key order, and forgets them. For
    /// a cache other than [`ChunkCache`], such as the GPU one, whose `invalidate` the game calls.
    pub fn take_changed(&mut self) -> Vec<ChunkKey> {
        std::mem::take(&mut self.changed).into_iter().collect()
    }

    /// Invalidates every chunk whose props changed since the last call in `cache`
    /// ([`ChunkCache::invalidate`], which drops the chunks its shadows reach too), and returns
    /// how many changed. Call it before [`ChunkCache::update`], so the update bakes them again.
    pub fn invalidate_changed(&mut self, cache: &mut ChunkCache) -> usize {
        let changed = self.take_changed();
        for &key in &changed {
            cache.invalidate(key);
        }
        changed.len()
    }
}
