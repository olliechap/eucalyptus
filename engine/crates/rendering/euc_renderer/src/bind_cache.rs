//! Bind groups kept across frames (REND-30).
//!
//! A pass executor that binds the same resources every frame gets the same bind group back:
//! [`BindGroupCache::bind`] keys a group by its layout and its entries' handles, creates it on
//! the first frame that asks for it and hands the kept handle out after that. A steady frame
//! then builds no [`BindGroupDesc`] (whose label and entries are heap allocations) and creates
//! no backend bind group, where [`CommandEncoder::bind_transient`] did both on every bind.
//!
//! Handles are generational, so a destroyed buffer or texture never matches a kept group again:
//! a group whose resources went stops being asked for and is destroyed once it has gone unused
//! for [`BIND_GROUP_KEEP_FRAMES`] frames. The RHI frees it only after the GPU work that used it.
//! A [`BindingResource::TextureArray`], or more than [`MAX_CACHED_ENTRIES`] entries, is not
//! kept: it binds as a transient group, as before.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, MutexGuard};

use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindingResource, Buffer,
    CommandEncoder, Device, Sampler, Texture, TextureView,
};

/// Most entries a kept group has; a larger group binds as a transient one.
pub const MAX_CACHED_ENTRIES: usize = 24;

/// Frames a kept group may go unused before it is destroyed.
pub const BIND_GROUP_KEEP_FRAMES: u64 = 3;

/// One entry's resource, by handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum ResourceKey {
    #[default]
    Empty,
    Buffer {
        buffer: Buffer,
        offset: u64,
        size: Option<u64>,
    },
    Texture(Texture),
    TextureMip {
        texture: Texture,
        mip: u32,
    },
    View(TextureView),
    Sampler(Sampler),
}

impl ResourceKey {
    /// `None` for a binding array, which is not kept.
    fn of(resource: &BindingResource) -> Option<Self> {
        Some(match *resource {
            BindingResource::Buffer {
                buffer,
                offset,
                size,
            } => Self::Buffer {
                buffer,
                offset,
                size,
            },
            BindingResource::Texture(texture) => Self::Texture(texture),
            BindingResource::TextureMip { texture, mip } => Self::TextureMip { texture, mip },
            BindingResource::View(view) => Self::View(view),
            BindingResource::Sampler(sampler) => Self::Sampler(sampler),
            BindingResource::TextureArray(_) => return None,
        })
    }

    fn resource(self) -> BindingResource {
        match self {
            Self::Buffer {
                buffer,
                offset,
                size,
            } => BindingResource::Buffer {
                buffer,
                offset,
                size,
            },
            Self::Texture(texture) => BindingResource::Texture(texture),
            Self::TextureMip { texture, mip } => BindingResource::TextureMip { texture, mip },
            Self::View(view) => BindingResource::View(view),
            Self::Sampler(sampler) => BindingResource::Sampler(sampler),
            Self::Empty => unreachable!("an empty key is past the group's length"),
        }
    }
}

/// A group: its layout and its entries in the order given. Compared and hashed over its first
/// `len` entries only.
#[derive(Clone, Copy, Debug)]
struct GroupKey {
    layout: BindGroupLayout,
    len: u8,
    entries: [(u32, ResourceKey); MAX_CACHED_ENTRIES],
}

impl GroupKey {
    fn used(&self) -> &[(u32, ResourceKey)] {
        &self.entries[..self.len as usize]
    }

    fn entries(&self) -> impl Iterator<Item = BindGroupEntry> + '_ {
        self.used().iter().map(|&(binding, key)| BindGroupEntry {
            binding,
            resource: key.resource(),
        })
    }
}

impl PartialEq for GroupKey {
    fn eq(&self, other: &Self) -> bool {
        self.layout == other.layout && self.used() == other.used()
    }
}

impl Eq for GroupKey {}

impl Hash for GroupKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.layout.hash(state);
        self.used().hash(state);
    }
}

/// What [`BindGroupCache`] has done since it was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BindCacheStats {
    /// Binds served by a kept group.
    pub hits: u64,
    /// Kept groups created.
    pub created: u64,
    /// Binds made as transient groups: a binding array, too many entries, or a failed create.
    pub transient: u64,
    /// Kept groups destroyed after going unused.
    pub evicted: u64,
    /// Kept groups held now.
    pub live: usize,
}

#[derive(Default)]
struct Inner {
    groups: HashMap<GroupKey, (BindGroup, u64)>,
    frame: u64,
    stats: BindCacheStats,
}

/// Bind groups kept across frames, keyed by layout and resources. Shared by every recording
/// thread; [`crate::ResourcePool`] owns the renderer's and ends its frames.
#[derive(Default)]
pub struct BindGroupCache {
    inner: Mutex<Inner>,
}

impl BindGroupCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Binds `entries` with `layout` at group `index` of the open pass: the kept group for them,
    /// created now if there is none. `label` names a group made here.
    pub fn bind(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        index: u32,
        label: &str,
        layout: BindGroupLayout,
        entries: impl IntoIterator<Item = BindGroupEntry>,
    ) {
        let mut key = GroupKey {
            layout,
            len: 0,
            entries: [(0, ResourceKey::Empty); MAX_CACHED_ENTRIES],
        };
        let mut entries = entries.into_iter();
        while let Some(entry) = entries.next() {
            let slot = key.len as usize;
            match ResourceKey::of(&entry.resource) {
                Some(resource) if slot < MAX_CACHED_ENTRIES => {
                    key.entries[slot] = (entry.binding, resource);
                    key.len += 1;
                }
                // Not kept: bind what was given as a transient group.
                _ => {
                    let all = key.entries().chain([entry]).chain(entries).collect();
                    self.lock().stats.transient += 1;
                    encoder.bind_transient(index, &desc(label, layout, all));
                    return;
                }
            }
        }
        let mut inner = self.lock();
        let frame = inner.frame;
        if let Some((group, used)) = inner.groups.get_mut(&key) {
            *used = frame;
            let group = *group;
            inner.stats.hits += 1;
            drop(inner);
            encoder.set_bind_group(index, group);
            return;
        }
        let made = desc(label, layout, key.entries().collect());
        match device.create_bind_group(&made) {
            Ok(group) => {
                inner.groups.insert(key, (group, frame));
                inner.stats.created += 1;
                drop(inner);
                encoder.set_bind_group(index, group);
            }
            // The transient path reports the error and skips the pass's draws, as before.
            Err(_) => {
                inner.stats.transient += 1;
                drop(inner);
                encoder.bind_transient(index, &made);
            }
        }
    }

    /// Ends a frame: destroys the kept groups no frame has bound for
    /// [`BIND_GROUP_KEEP_FRAMES`] frames.
    pub fn end_frame(&self, device: &Device) {
        let mut inner = self.lock();
        let frame = inner.frame;
        let mut evicted = 0;
        inner.groups.retain(|_, (group, used)| {
            let keep = *used + BIND_GROUP_KEEP_FRAMES >= frame;
            if !keep {
                device.destroy_bind_group(*group);
                evicted += 1;
            }
            keep
        });
        inner.stats.evicted += evicted;
        inner.frame += 1;
    }

    /// Destroys every kept group.
    pub fn clear(&self, device: &Device) {
        let mut inner = self.lock();
        let evicted = inner.groups.len() as u64;
        for (_, (group, _)) in inner.groups.drain() {
            device.destroy_bind_group(group);
        }
        inner.stats.evicted += evicted;
    }

    pub fn stats(&self) -> BindCacheStats {
        let inner = self.lock();
        BindCacheStats {
            live: inner.groups.len(),
            ..inner.stats
        }
    }
}

fn desc(label: &str, layout: BindGroupLayout, entries: Vec<BindGroupEntry>) -> BindGroupDesc {
    BindGroupDesc {
        label: label.to_string(),
        layout,
        entries,
    }
}

/// Where a recorder that runs both inside a render graph pass and in a submit of its own records
/// and binds (REND-53): a [`crate::PassContext`] binds groups kept across frames
/// ([`crate::PassContext::bind`]); a bare [`CommandEncoder`], outside any frame (a bake, a
/// tool's one-off submit), binds a transient group as before.
pub trait Recorder {
    /// The encoder commands go to.
    fn encoder(&mut self) -> &mut CommandEncoder;

    /// Binds `entries` with `layout` at group `index`.
    fn bind(
        &mut self,
        index: u32,
        label: &str,
        layout: BindGroupLayout,
        entries: impl IntoIterator<Item = BindGroupEntry>,
    );

    /// [`Self::bind`] with `resources` at bindings 0, 1, 2... in order.
    fn bind_sequential(
        &mut self,
        index: u32,
        label: &str,
        layout: BindGroupLayout,
        resources: impl IntoIterator<Item = BindingResource>,
    ) {
        self.bind(index, label, layout, sequential(resources));
    }

    /// [`Self::bind`] with a description made ahead.
    fn bind_desc(&mut self, index: u32, desc: &BindGroupDesc) {
        self.bind(
            index,
            &desc.label,
            desc.layout,
            desc.entries.iter().cloned(),
        );
    }
}

impl Recorder for CommandEncoder {
    fn encoder(&mut self) -> &mut CommandEncoder {
        self
    }

    fn bind(
        &mut self,
        index: u32,
        label: &str,
        layout: BindGroupLayout,
        entries: impl IntoIterator<Item = BindGroupEntry>,
    ) {
        self.bind_transient(index, &desc(label, layout, entries.into_iter().collect()));
    }
}

impl Recorder for crate::PassContext<'_> {
    fn encoder(&mut self) -> &mut CommandEncoder {
        self.encoder
    }

    fn bind(
        &mut self,
        index: u32,
        label: &str,
        layout: BindGroupLayout,
        entries: impl IntoIterator<Item = BindGroupEntry>,
    ) {
        crate::PassContext::bind(self, index, label, layout, entries);
    }
}

/// `resources` numbered 0, 1, 2... in order, as [`BindGroupDesc::sequential`] numbers them.
pub fn sequential<I>(resources: I) -> impl Iterator<Item = BindGroupEntry>
where
    I: IntoIterator<Item = BindingResource>,
{
    resources
        .into_iter()
        .enumerate()
        .map(|(binding, resource)| BindGroupEntry {
            binding: binding as u32,
            resource,
        })
}
