//! A client's follow: checks each field's descriptor against the client's own field, tracks each
//! region as `Unsynced`, `Assembling` a catch-up or `Synced { seq }`, applies each region's
//! batches in seq order, assembles one catch-up at a time and loads it, flags a resync on a gap
//! or a refused catch-up, and sends the client's own requests and resyncs.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Entity, QueryState, Resource, SystemDesc, World};
use euc_kernel::App;
use euc_kernel::FramePhase;
use euc_replication::{
    ReplicationClient, ReplicationError, ReplicationPlugin, RpcInbox, RpcReceived,
};
use euc_voxel_data::{decode_chunk_edits, encode_edits, VoxelEdit};

use crate::desc::FieldEntry;
use crate::keyframe::{ReplayRegionSeed, SeedRegion};
use crate::server::PixelBucket;
use crate::validate::{check_edits, edit_len, request_cost, EditCaps};
use crate::{
    batch_message_bytes, NetEdits, NetVoxelField, NetVoxelRegion, VoxelEditBatch, VoxelEditRequest,
    VoxelFollowStats, VoxelNetDesc, VoxelNetError, VoxelNetFields, VoxelRegionPage, VoxelResync,
    EDITS_HEADER_BYTES, MAX_ASSEMBLY_BUFFER_BYTES, MAX_EDITS_PER_REQUEST, MAX_EDIT_BYTES,
    MAX_PAGE_BYTES, MAX_REGION_PIXELS, RESYNC_PER_SECOND, RESYNC_RETRY_SECONDS,
};

/// The client's `NetSend` callback that sends its flagged resyncs.
pub const RESYNC_CALLBACK: &str = "voxel_net.resync";
/// Before replication's send (order -10) in `NetSend`.
pub const RESYNC_ORDER: i32 = -20;

/// A client's `Tick` system that follows the server's fields.
pub const FOLLOW_SYSTEM: &str = "voxel_net.follow";

/// Where a client's copy of one region stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoxelFollowState {
    /// Not following: never spawned, despawned, edited before this client could follow it, or
    /// past a gap. Nothing is applied; the region shows what it held (its base, unless it was
    /// followed before). The server's catch-up brings it up to date.
    Unsynced,
    /// Assembling a catch-up at `seq`: `have` of its `of` pages, in order.
    Assembling { seq: u32, have: u16, of: u16 },
    /// Following: the region holds the server's state at `seq`.
    Synced { seq: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Check {
    /// No descriptor yet.
    Waiting,
    Matched,
    Mismatch(&'static str),
}

#[derive(Clone, Copy, Debug)]
struct RegionFollow {
    proxy: Option<Entity>,
    state: VoxelFollowState,
    /// Whether a batch was applied since the region last held its base.
    applied: bool,
    warned: bool,
    seen: bool,
    /// A resync waits to be sent for it (one flag a region, E9).
    resync: bool,
    /// The server tick its last resync was sent at, while it has not synced since: a region
    /// still `Unsynced` [`RESYNC_RETRY_SECONDS`] later asks again (C3).
    sent_at: Option<u64>,
}

impl Default for RegionFollow {
    fn default() -> Self {
        Self {
            proxy: None,
            state: VoxelFollowState::Unsynced,
            applied: false,
            warned: false,
            seen: false,
            resync: false,
            sent_at: None,
        }
    }
}

/// A catch-up run: its field, region index, seq and page count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RunKey {
    field: u8,
    i: usize,
    seq: u32,
    pages: u16,
}

/// The one catch-up being assembled (V12, G2): its run and the next page it takes. Its bytes and
/// its buffered batches live in [`VoxelFollow`], kept between assemblies.
#[derive(Clone, Copy, Debug)]
struct Assembly {
    run: RunKey,
    next: u16,
    /// The batch buffer passed [`MAX_ASSEMBLY_BUFFER_BYTES`]: the catch-up still loads, then the
    /// region resyncs.
    overflowed: bool,
}

#[derive(Debug)]
struct FieldFollow {
    descriptor: Option<Entity>,
    check: Check,
    caps: EditCaps,
    pixels_per_s: u32,
    regions: Vec<RegionFollow>,
}

/// A client's follow state, a world resource.
#[derive(Debug, Default)]
pub struct VoxelFollow {
    desc: Option<VoxelNetDesc>,
    fields: BTreeMap<u8, FieldFollow>,
    stats: VoxelFollowStats,
    bucket: Option<PixelBucket>,
    descriptors: Vec<(Entity, NetVoxelField)>,
    regions: Vec<(Entity, NetVoxelRegion)>,
    batches: Vec<RpcReceived<VoxelEditBatch>>,
    pages: Vec<RpcReceived<VoxelRegionPage>>,
    assembly: Option<Assembly>,
    /// The assembly's bytes so far, at most its region's bound.
    assembly_bytes: Vec<u8>,
    /// The batches above the assembly's seq for its region, in arrival order, and their message
    /// bytes, at most [`MAX_ASSEMBLY_BUFFER_BYTES`] (G4).
    buffer: Vec<VoxelEditBatch>,
    buffer_bytes: u64,
    /// A refused run whose remaining pages are dropped; its region resyncs when it ends (G2).
    dropped_run: Option<RunKey>,
    resync_bucket: Option<PixelBucket>,
    /// The flat region index the next resync search starts at.
    resync_cursor: usize,
}

impl Resource for VoxelFollow {}

impl VoxelFollow {
    pub fn stats(&self) -> &VoxelFollowStats {
        &self.stats
    }

    /// The bytes held now: the assembly's, and the buffer's as it charges them (G4). For the
    /// `voxel_page_assembly` fuzz target's bounds.
    #[doc(hidden)]
    pub fn held_bytes(&self) -> (usize, u64) {
        (self.assembly_bytes.len(), self.buffer_bytes)
    }

    /// How the follow was installed.
    pub fn desc(&self) -> Option<VoxelNetDesc> {
        self.desc
    }

    /// The descriptor proxy the follow last checked for `field`.
    pub fn descriptor(&self, field: u8) -> Option<Entity> {
        self.fields.get(&field).and_then(|f| f.descriptor)
    }
}

/// The follow's queries, kept between ticks so a tick builds none.
pub struct VoxelFollowSystem {
    descriptors: QueryState<(Entity, &'static NetVoxelField), ()>,
    regions: QueryState<(Entity, &'static NetVoxelRegion), ()>,
}

impl VoxelFollowSystem {
    pub fn new(world: &mut World) -> Self {
        Self {
            descriptors: world.query(),
            regions: world.query(),
        }
    }

    /// One tick of the follow: the descriptors, then the regions, then the pages and then the
    /// batches received since the last tick. A tick with nothing new allocates nothing, with or
    /// without an assembly in flight or a full buffer.
    pub fn run(&mut self, world: &mut World) {
        let Some(mut follow) = world.resource_mut::<VoxelFollow>().map(std::mem::take) else {
            return;
        };
        follow.descriptors.clear();
        follow
            .descriptors
            .extend(self.descriptors.iter(world).map(|(e, d)| (e, *d)));
        follow.regions.clear();
        follow
            .regions
            .extend(self.regions.iter(world).map(|(e, r)| (e, *r)));
        if let Some(mut fields) = world.resource_mut::<VoxelNetFields>().map(std::mem::take) {
            follow.descriptors_pass(&mut fields);
            follow.regions_pass(&mut fields);
            // A replay seek's keyframe state, after the reset of the regions it respawned and
            // before the pages and batches above it (REPL-41 R5).
            if let Some(seed) = world.resource_mut::<ReplayRegionSeed>()
                && seed.tick().is_some()
            {
                let seed = seed.take();
                follow.seed_pass(&mut fields, seed.regions);
            }
            // A tick's pages before its batches: page 0 of a catch-up is queued before any batch
            // above its seq, so its batches are buffered, never dropped (G4).
            if let Some(inbox) = world.resource_mut::<RpcInbox<VoxelRegionPage>>()
                && !inbox.is_empty()
            {
                follow.pages.extend(inbox.drain());
            }
            follow.pages_pass(&mut fields);
            if let Some(inbox) = world.resource_mut::<RpcInbox<VoxelEditBatch>>()
                && !inbox.is_empty()
            {
                follow.batches.extend(inbox.drain());
            }
            follow.batches_pass(&mut fields);
            if let Some(slot) = world.resource_mut::<VoxelNetFields>() {
                *slot = fields;
            }
        }
        if let Some(slot) = world.resource_mut::<VoxelFollow>() {
            *slot = follow;
        }
    }
}

impl VoxelFollow {
    fn descriptors_pass(&mut self, fields: &mut VoxelNetFields) {
        for entry in fields.entries_mut() {
            let id = entry.field.id;
            let f = self.fields.entry(id).or_insert_with(|| FieldFollow {
                descriptor: None,
                check: Check::Waiting,
                caps: EditCaps {
                    max_edits_per_request: 0,
                    max_edit_area: 0,
                },
                pixels_per_s: 0,
                regions: vec![RegionFollow::default(); entry.geom.region_count()],
            });
            // Several descriptors of one field: the lowest entity wins on every client.
            let found = self
                .descriptors
                .iter()
                .filter(|(_, d)| d.field == id)
                .min_by_key(|(e, _)| e.to_bits())
                .copied();
            let now = found.map(|(e, _)| e);
            if now != f.descriptor {
                // Keyed on the proxy's own entity, never its `NetEntity`, which a reconnect can
                // reuse (R9): a new connection, a disconnect or a replay seek despawns it.
                reset_field(f, entry);
                if self.assembly.is_some_and(|a| a.run.field == id) {
                    self.assembly = None;
                    self.buffer.clear();
                    self.buffer_bytes = 0;
                }
                if self.dropped_run.is_some_and(|r| r.field == id) {
                    self.dropped_run = None;
                }
                f.descriptor = now;
                f.check = match found {
                    None => Check::Waiting,
                    Some((_, d)) => match mismatch(&d, entry) {
                        None => Check::Matched,
                        Some(what) => {
                            self.stats.mismatched += 1;
                            tracing::error!(
                                field = id,
                                what,
                                "the server's voxel field differs from this client's; it is not \
                                 followed"
                            );
                            Check::Mismatch(what)
                        }
                    },
                };
            }
            if let Some((_, d)) = found {
                f.caps = EditCaps {
                    max_edits_per_request: u32::from(d.max_edits_per_request)
                        .min(MAX_EDITS_PER_REQUEST),
                    max_edit_area: d.max_edit_area.min(MAX_REGION_PIXELS),
                };
                f.pixels_per_s = d.pixels_per_s;
            }
        }
    }

    fn regions_pass(&mut self, fields: &mut VoxelNetFields) {
        for (&id, f) in self.fields.iter_mut() {
            let Some(entry) = fields.entry_mut(id) else {
                continue;
            };
            if f.check != Check::Matched {
                continue;
            }
            for r in &mut f.regions {
                r.seen = false;
            }
            let mut refused = None;
            for &(e, n) in self.regions.iter().filter(|(_, n)| n.field == id) {
                let Some(i) = entry.geom.index(n.region_x, n.region_y) else {
                    refused = Some("a region past the field");
                    break;
                };
                let rect = entry.geom.rect(n.region_x, n.region_y);
                if [n.rect_x, n.rect_y, n.rect_w, n.rect_h] != rect {
                    refused = Some("a region's rect");
                    break;
                }
                if n.base_hash as u64 != entry.region_hashes[i] {
                    // The fold matched, so this is a broken or lying server: the whole field
                    // is refused, never one region (R4).
                    refused = Some("a region's base hash");
                    break;
                }
                let r = &mut f.regions[i];
                r.seen = true;
                if r.proxy == Some(e) {
                    continue;
                }
                r.proxy = Some(e);
                r.warned = false;
                r.resync = false;
                r.sent_at = None;
                // A new proxy is a new spawn: whatever was assembled or refused for the old one
                // goes (G2).
                if self
                    .assembly
                    .is_some_and(|a| a.run.field == id && a.run.i == i)
                {
                    self.assembly = None;
                    self.buffer.clear();
                    self.buffer_bytes = 0;
                }
                if self.dropped_run.is_some_and(|k| k.field == id && k.i == i) {
                    self.dropped_run = None;
                }
                r.state = if n.edited {
                    VoxelFollowState::Unsynced
                } else {
                    if r.applied {
                        to_base(entry, i);
                        r.applied = false;
                    }
                    VoxelFollowState::Synced { seq: 0 }
                };
            }
            if let Some(what) = refused {
                self.stats.mismatched += 1;
                tracing::error!(
                    field = id,
                    what,
                    "the server's voxel field differs from this client's; it is not followed"
                );
                reset_field(f, entry);
                f.check = Check::Mismatch(what);
                continue;
            }
            for (i, r) in f.regions.iter_mut().enumerate() {
                if r.seen || r.proxy.is_none() {
                    continue;
                }
                // Left this client's view: it keeps what it holds, but follows nothing, and
                // its assembly or refused run goes (G2).
                r.proxy = None;
                r.state = VoxelFollowState::Unsynced;
                r.resync = false;
                r.sent_at = None;
                if self
                    .assembly
                    .is_some_and(|a| a.run.field == id && a.run.i == i)
                {
                    self.assembly = None;
                    self.buffer.clear();
                    self.buffer_bytes = 0;
                }
                if self.dropped_run.is_some_and(|k| k.field == id && k.i == i) {
                    self.dropped_run = None;
                }
            }
        }
    }

    /// Loads each region a replay seek's keyframe seeded, as a finished catch-up loads
    /// (absolute, then `Synced { seq }`), into a region the seek respawned `Unsynced`. Pages
    /// that are incomplete or do not decode leave it `Unsynced` at its base, never half-loaded.
    fn seed_pass(
        &mut self,
        fields: &mut VoxelNetFields,
        seed: BTreeMap<(u8, [u16; 2]), SeedRegion>,
    ) {
        for ((id, coord), region) in seed {
            let (Some(f), Some(entry)) = (self.fields.get_mut(&id), fields.entry_mut(id)) else {
                self.stats.seeds_dropped += 1;
                continue;
            };
            let Some(i) = entry.geom.index(coord[0], coord[1]) else {
                self.stats.seeds_dropped += 1;
                continue;
            };
            let r = &mut f.regions[i];
            if f.check != Check::Matched
                || r.proxy.is_none()
                || r.state != VoxelFollowState::Unsynced
            {
                self.stats.seeds_dropped += 1;
                continue;
            }
            let rect = entry.geom.rect(coord[0], coord[1]);
            let loaded = region.bytes().and_then(|bytes| {
                let chunk_region = entry.chunks.region(rect).ok()?;
                let edits = decode_chunk_edits(&bytes, &chunk_region).ok()?;
                entry.chunks.load_region_edits(&chunk_region, &edits).ok()
            });
            if loaded.is_none() {
                self.stats.seeds_refused += 1;
                continue;
            }
            r.applied = true;
            r.warned = false;
            r.state = VoxelFollowState::Synced { seq: region.seq };
            self.stats.seeds_loaded += 1;
        }
    }

    /// The catch-up pages (V12, R8, G2), in arrival order, which is the server's order.
    fn pages_pass(&mut self, fields: &mut VoxelNetFields) {
        let mut pages = std::mem::take(&mut self.pages);
        for p in pages.drain(..) {
            self.page(fields, &p.rpc);
        }
        self.pages = pages;
    }

    fn page(&mut self, fields: &mut VoxelNetFields, p: &VoxelRegionPage) {
        let (Some(f), Some(entry)) = (self.fields.get_mut(&p.field), fields.entry_mut(p.field))
        else {
            self.stats.pages_dropped += 1;
            return;
        };
        let Some(i) = entry.geom.index(p.region_x, p.region_y) else {
            self.stats.pages_dropped += 1;
            return;
        };
        let r = &mut f.regions[i];
        // A page for a region with no proxy: the server has abandoned that catch-up or is about
        // to (V12). Dropped, no resync.
        if f.check != Check::Matched || r.proxy.is_none() {
            self.stats.pages_dropped += 1;
            return;
        }
        // R8: at or below a `Synced` region's seq, dropped with no resync and no refusal, so a
        // quiet re-entry never loops.
        if let VoxelFollowState::Synced { seq } = r.state
            && p.seq <= seq
        {
            self.stats.pages_dropped += 1;
            return;
        }
        let key = RunKey {
            field: p.field,
            i,
            seq: p.seq,
            pages: p.pages,
        };
        let same_run = |k: &RunKey| k.field == key.field && k.i == key.i && k.seq == key.seq;
        // The rest of a refused run is dropped; its end re-arms the resync (G2).
        if let Some(run) = self.dropped_run
            && same_run(&run)
            && p.page != 0
        {
            self.stats.pages_dropped += 1;
            if u32::from(p.page) + 1 >= u32::from(run.pages) {
                r.resync = true;
                self.dropped_run = None;
            }
            return;
        }
        if p.page == 0 {
            // A page 0 of another run ends a refused one: its region resyncs now.
            if let Some(run) = self.dropped_run.take()
                && !same_run(&run)
                && let Some(rf) = self.fields.get_mut(&run.field)
            {
                rf.regions[run.i].resync = true;
            }
            match self.assembly {
                Some(a) if same_run(&a.run) => self.stats.assembly_restarted += 1,
                Some(a) => {
                    self.stats.assembly_replaced += 1;
                    // The replaced region stays `Unsynced`, as the server holds it.
                    if let Some(of) = self.fields.get_mut(&a.run.field) {
                        of.regions[a.run.i].state = VoxelFollowState::Unsynced;
                    }
                }
                None => {}
            }
            self.assembly = None;
            self.buffer.clear();
            self.buffer_bytes = 0;
            let Some(f) = self.fields.get_mut(&p.field) else {
                return;
            };
            let r = &mut f.regions[i];
            let rect = entry.geom.rect(p.region_x, p.region_y);
            let bound = entry
                .chunks
                .region(rect)
                .map(|g| g.max_encoded_len().div_ceil(MAX_PAGE_BYTES))
                .unwrap_or(0);
            if p.pages == 0 || usize::from(p.pages) > bound {
                self.stats.pages_refused += 1;
                r.state = VoxelFollowState::Unsynced;
                if p.pages <= 1 {
                    r.resync = true;
                } else {
                    self.dropped_run = Some(key);
                }
                return;
            }
            let _ = r;
            self.assembly_bytes.clear();
            self.assembly_bytes.extend_from_slice(&p.bytes.0);
            self.assembly = Some(Assembly {
                run: key,
                next: 1,
                overflowed: false,
            });
            if let Some(f) = self.fields.get_mut(&p.field) {
                f.regions[i].state = VoxelFollowState::Assembling {
                    seq: p.seq,
                    have: 1,
                    of: p.pages,
                };
            }
            if p.pages == 1 {
                self.finish(entry);
            }
            return;
        }
        // A page other than 0: it must be the next page of the open assembly.
        let Some(a) = self.assembly.as_mut().filter(|a| same_run(&a.run)) else {
            self.stats.pages_dropped += 1;
            return;
        };
        if p.pages != a.run.pages || p.page != a.next {
            let run = a.run;
            self.stats.pages_refused += 1;
            self.assembly = None;
            self.buffer.clear();
            self.buffer_bytes = 0;
            r.state = VoxelFollowState::Unsynced;
            if u32::from(p.page) + 1 >= u32::from(run.pages) {
                r.resync = true;
            } else {
                self.dropped_run = Some(run);
            }
            return;
        }
        a.next += 1;
        let (next, of) = (a.next, a.run.pages);
        self.assembly_bytes.extend_from_slice(&p.bytes.0);
        r.state = VoxelFollowState::Assembling {
            seq: p.seq,
            have: next,
            of,
        };
        if next == of {
            self.finish(entry);
        }
    }

    /// The assembly's last page is in: decode, load (absolute), `Synced { S }`, then the
    /// buffered batches above `S` in order, stopping at a gap (G5). Bytes that do not decode
    /// are a refusal at the run's end, so the region resyncs now. A buffer that overflowed
    /// loads the catch-up and resyncs.
    fn finish(&mut self, entry: &mut FieldEntry) {
        let Some(a) = self.assembly.take() else {
            return;
        };
        let Some(f) = self.fields.get_mut(&a.run.field) else {
            return;
        };
        let r = &mut f.regions[a.run.i];
        let [rx, ry] = entry.geom.coord(a.run.i);
        let rect = entry.geom.rect(rx, ry);
        let loaded = entry.chunks.region(rect).ok().and_then(|region| {
            let edits = decode_chunk_edits(&self.assembly_bytes, &region).ok()?;
            entry.chunks.load_region_edits(&region, &edits).ok()
        });
        if loaded.is_none() {
            self.stats.pages_refused += 1;
            r.state = VoxelFollowState::Unsynced;
            r.resync = true;
            self.buffer.clear();
            self.buffer_bytes = 0;
            return;
        }
        self.stats.catchups_loaded += 1;
        r.applied = true;
        r.warned = false;
        let mut seq = a.run.seq;
        r.state = VoxelFollowState::Synced { seq };
        if a.overflowed {
            r.state = VoxelFollowState::Unsynced;
            r.resync = true;
        } else {
            for b in self.buffer.iter().filter(|b| b.seq > a.run.seq) {
                if b.seq != seq + 1 {
                    self.stats.gaps += 1;
                    r.state = VoxelFollowState::Unsynced;
                    r.resync = true;
                    break;
                }
                for e in &b.edits.0 {
                    entry.chunks.apply_within(e, rect);
                }
                seq = b.seq;
                r.state = VoxelFollowState::Synced { seq };
                self.stats.applied += 1;
            }
        }
        self.buffer.clear();
        self.buffer_bytes = 0;
    }

    fn batches_pass(&mut self, fields: &mut VoxelNetFields) {
        let mut batches = std::mem::take(&mut self.batches);
        for b in batches.drain(..) {
            let b = b.rpc;
            let (Some(f), Some(entry)) = (self.fields.get_mut(&b.field), fields.entry_mut(b.field))
            else {
                self.stats.dropped += 1;
                continue;
            };
            let Some(i) = entry.geom.index(b.region_x, b.region_y) else {
                self.stats.dropped += 1;
                continue;
            };
            let r = &mut f.regions[i];
            if f.check != Check::Matched || r.proxy.is_none() {
                self.stats.dropped += 1;
                continue;
            }
            let next = match r.state {
                VoxelFollowState::Synced { seq } => {
                    if b.seq <= seq {
                        self.stats.stale += 1;
                        continue;
                    }
                    if b.seq != seq + 1 {
                        // Never applied past a gap (G5): the region resyncs.
                        self.stats.gaps += 1;
                        r.state = VoxelFollowState::Unsynced;
                        r.resync = true;
                        if !r.warned {
                            r.warned = true;
                            tracing::warn!(
                                field = b.field,
                                region_x = b.region_x,
                                region_y = b.region_y,
                                have = seq,
                                got = b.seq,
                                "a voxel region missed a batch; it resyncs"
                            );
                        }
                        continue;
                    }
                    true
                }
                VoxelFollowState::Assembling { seq, .. } => {
                    // Only the region being assembled buffers, bounded in bytes (G4).
                    if b.seq <= seq {
                        self.stats.stale += 1;
                        continue;
                    }
                    // Only into the assembly of this very region (#878 review N1).
                    let Some(a) = self
                        .assembly
                        .as_mut()
                        .filter(|a| a.run.field == b.field && a.run.i == i)
                    else {
                        self.stats.dropped += 1;
                        continue;
                    };
                    if a.overflowed {
                        self.stats.dropped += 1;
                        continue;
                    }
                    let mved = EDITS_HEADER_BYTES + b.edits.0.iter().map(edit_len).sum::<usize>();
                    let cost = batch_message_bytes(mved);
                    if self.buffer_bytes + cost > MAX_ASSEMBLY_BUFFER_BYTES {
                        a.overflowed = true;
                        self.buffer.clear();
                        self.buffer_bytes = 0;
                        self.stats.buffer_overflows += 1;
                        continue;
                    }
                    self.buffer_bytes += cost;
                    self.buffer.push(b);
                    self.stats.buffered += 1;
                    continue;
                }
                // The first batch ever closed for a region that holds its base is exact: the
                // base and seq 1 are the server's state at 1, whatever the spawn said.
                VoxelFollowState::Unsynced if b.seq == 1 && !r.applied => true,
                _ => false,
            };
            if !next {
                self.stats.dropped += 1;
                continue;
            }
            let rect = entry.geom.rect(b.region_x, b.region_y);
            for e in &b.edits.0 {
                entry.chunks.apply_within(e, rect);
            }
            r.applied = true;
            r.state = VoxelFollowState::Synced { seq: b.seq };
            self.stats.applied += 1;
        }
        self.batches = batches;
    }

    /// Sends the flagged resyncs from the cursor, under the client's own bucket of
    /// [`RESYNC_PER_SECOND`] (E9). `RateLimited` and `RpcQueueFull` keep the flag;
    /// `RpcNotConnected` (a replay) clears every flag, leaving the regions at what they hold.
    ///
    /// First, a region still `Unsynced` [`RESYNC_RETRY_SECONDS`] after its last resync was sent,
    /// with a proxy and no refused run in flight, is flagged again (#878 review C3): replication
    /// may have refused that resync as `RateLimited` on the server, and nothing else would ask.
    /// A region that synced or is assembling stops retrying. Allocates nothing.
    fn send_resyncs(&mut self, client: &mut ReplicationClient, fields: &VoxelNetFields) {
        let now = client.server_tick().unwrap_or(0);
        let hz = client.server_tick_rate().unwrap_or(60);
        let retry = RESYNC_RETRY_SECONDS * u64::from(hz);
        let dropped_run = self.dropped_run;
        for (&id, f) in self.fields.iter_mut() {
            for (i, r) in f.regions.iter_mut().enumerate() {
                let Some(t) = r.sent_at else {
                    continue;
                };
                if r.state != VoxelFollowState::Unsynced || r.proxy.is_none() {
                    r.sent_at = None;
                } else if !r.resync
                    && now.saturating_sub(t) >= retry
                    && !dropped_run.is_some_and(|k| k.field == id && k.i == i)
                {
                    r.resync = true;
                }
            }
        }
        let total: usize = self.fields.values().map(|f| f.regions.len()).sum();
        if total == 0
            || !self
                .fields
                .values()
                .any(|f| f.regions.iter().any(|r| r.resync))
        {
            return;
        }
        let pps = u32::from(RESYNC_PER_SECOND);
        let bucket = self
            .resync_bucket
            .get_or_insert_with(|| PixelBucket::full(now, pps, hz, 1));
        let start = self.resync_cursor % total;
        for k in 0..total {
            let flat = (start + k) % total;
            let mut base = 0;
            let Some((&id, f)) = self.fields.iter_mut().find(|(_, f)| {
                let hit = flat < base + f.regions.len();
                if !hit {
                    base += f.regions.len();
                }
                hit
            }) else {
                continue;
            };
            let i = flat - base;
            let r = &mut f.regions[i];
            if !r.resync {
                continue;
            }
            let Some(geom) = fields.geometry(id) else {
                continue;
            };
            if bucket.refill(now, pps, hz, 1) < 1 {
                break;
            }
            let [region_x, region_y] = geom.coord(i);
            let have = match r.state {
                VoxelFollowState::Synced { seq } => seq,
                _ => 0,
            };
            match client.send_rpc(VoxelResync {
                field: id,
                region_x,
                region_y,
                have,
            }) {
                Ok(()) => {
                    r.resync = false;
                    if r.sent_at.replace(now).is_some() {
                        self.stats.resyncs_retried += 1;
                    }
                    bucket.take(1, hz);
                    self.stats.resyncs_sent += 1;
                    self.resync_cursor = flat + 1;
                }
                Err(ReplicationError::RpcNotConnected) => {
                    for f in self.fields.values_mut() {
                        for r in &mut f.regions {
                            r.resync = false;
                        }
                    }
                    return;
                }
                Err(_) => break,
            }
        }
    }
}

/// What differs between the server's descriptor and the client's field, naming the first
/// geometry field that does; the fold covers them all and the bases.
fn mismatch(d: &NetVoxelField, entry: &FieldEntry) -> Option<&'static str> {
    let g = &entry.geom;
    if d.base_hash as u64 == entry.fold
        && (d.width, d.height) == (g.width, g.height)
        && u32::from(d.chunk_size) == g.chunk_size
        && d.region_chunks == g.region_chunks
        && d.texels == g.texels
    {
        return None;
    }
    Some(if (d.width, d.height) != (g.width, g.height) {
        "field size"
    } else if u32::from(d.chunk_size) != g.chunk_size {
        "chunk size"
    } else if d.region_chunks != g.region_chunks {
        "region side"
    } else if d.texels != g.texels {
        "texels"
    } else {
        "base"
    })
}

/// Puts region `i` back to its base.
fn to_base(entry: &mut FieldEntry, i: usize) {
    let [rx, ry] = entry.geom.coord(i);
    let rect = entry.geom.rect(rx, ry);
    match entry.chunks.region(rect) {
        Ok(region) => {
            if let Err(e) = entry.chunks.load_region_edits(&region, &[]) {
                tracing::warn!("a voxel region could not go back to its base: {e}");
            }
        }
        Err(e) => tracing::warn!("a voxel region could not go back to its base: {e}"),
    }
}

/// Every region of the field back to its base and forgotten.
fn reset_field(f: &mut FieldFollow, entry: &mut FieldEntry) {
    for (i, r) in f.regions.iter_mut().enumerate() {
        if r.applied {
            to_base(entry, i);
        }
        *r = RegionFollow::default();
    }
}

/// Installs the follow in a client's `world`: the [`VoxelFollow`] resource and the
/// [`FOLLOW_SYSTEM`] system. The client's fields are the world's [`VoxelNetFields`], which it
/// fills (with the same `desc`) before or after; a field the client lacks is not followed.
pub fn install_voxel_follow(world: &mut World, desc: VoxelNetDesc) {
    if world.resource::<VoxelFollow>().is_some() {
        return;
    }
    if world.resource::<VoxelNetFields>().is_none() {
        world.insert_resource(VoxelNetFields::new());
    }
    world.insert_resource(VoxelFollow {
        desc: Some(desc),
        ..VoxelFollow::default()
    });
    let mut system = VoxelFollowSystem::new(world);
    world.add_system_with(
        SystemDesc {
            name: FOLLOW_SYSTEM,
            reads: &[],
            writes: &[],
        },
        move |world: &mut World| system.run(world),
    );
}

/// Adds the follow to a client's app: [`install_voxel_follow`] on the plugin's world, and
/// [`send_voxel_resyncs`] as a `NetSend` callback at [`RESYNC_ORDER`], before replication's
/// send. The game runs the world's schedule in `Tick`.
pub fn add_voxel_follow(app: &mut App, plugin: &ReplicationPlugin, desc: VoxelNetDesc) {
    let world = Arc::clone(plugin.host().world());
    match world.lock() {
        Ok(mut w) => install_voxel_follow(&mut w, desc),
        Err(_) => {
            return tracing::warn!("the voxel follow was not added: the world's lock is poisoned")
        }
    };
    // A replay player seeds the follow from each seek's keyframe (REPL-41).
    if let Some(player) = plugin.player() {
        match player.lock() {
            Ok(mut player) => {
                if let Err(e) = player.add_keyframe_sink(
                    crate::keyframe::VOXEL_KEYFRAME_SOURCE,
                    crate::keyframe::read_regions,
                ) {
                    tracing::warn!("the voxel replay seed was not added: {e}");
                }
            }
            Err(_) => tracing::warn!("the voxel replay seed was not added: the lock is poisoned"),
        }
    }
    let Some(client) = plugin.client() else {
        return tracing::warn!("the voxel follow sends no resyncs: the plugin is not a client's");
    };
    app.frame_loop_mut().add_phase_callback(
        FramePhase::NetSend,
        RESYNC_ORDER,
        RESYNC_CALLBACK,
        move |_| {
            let Ok(mut client) = client.lock() else {
                return tracing::warn!("voxel resyncs skipped: the client lock is poisoned");
            };
            let Ok(mut world) = world.lock() else {
                return tracing::warn!("voxel resyncs skipped: the world lock is poisoned");
            };
            send_voxel_resyncs(&mut client, &mut world);
        },
    );
}

/// Feeds `pages` and then `batches` to the follow as one tick's arrivals, after any in its
/// inboxes, and runs it: the `voxel_page_assembly` fuzz target's entry. Not for games.
#[doc(hidden)]
pub fn follow_arrivals(
    system: &mut VoxelFollowSystem,
    world: &mut World,
    pages: &[VoxelRegionPage],
    batches: &[VoxelEditBatch],
) {
    fn arrival<R: euc_replication::Rpc>(rpc: R) -> RpcReceived<R> {
        RpcReceived {
            from: euc_transport::ConnectionId(0),
            rpc,
            tick: 0,
            about: None,
        }
    }
    if let Some(follow) = world.resource_mut::<VoxelFollow>() {
        follow.pages.extend(pages.iter().cloned().map(arrival));
        follow.batches.extend(batches.iter().cloned().map(arrival));
    }
    system.run(world);
}

/// Sends the resyncs the follow flagged (a gap, a refused catch-up at its run's end, or an
/// overflowed buffer), one flag a region, under the client's own bucket of
/// [`RESYNC_PER_SECOND`] a second, from a cursor so a region that keeps re-flagging cannot
/// starve the others. [`add_voxel_follow`] runs it before each send; a core driven directly
/// calls it before `ReplicationClient::send`. Allocates nothing.
pub fn send_voxel_resyncs(client: &mut ReplicationClient, world: &mut World) {
    let Some(mut follow) = world.resource_mut::<VoxelFollow>().map(std::mem::take) else {
        return;
    };
    if let Some(fields) = world.resource::<VoxelNetFields>() {
        follow.send_resyncs(client, fields);
    }
    if let Some(slot) = world.resource_mut::<VoxelFollow>() {
        *slot = follow;
    }
}

/// Where the client's copy of region `region` of `field` stands. `UnknownField` for a field the
/// client does not hold, `Mismatch` for one whose descriptor it refused, `Region` for a
/// coordinate past the field.
pub fn follow_state(
    world: &World,
    field: u8,
    region: [u16; 2],
) -> Result<VoxelFollowState, VoxelNetError> {
    let geom = world
        .resource::<VoxelNetFields>()
        .and_then(|f| f.geometry(field).copied())
        .ok_or(VoxelNetError::UnknownField(field))?;
    let i = geom
        .index(region[0], region[1])
        .ok_or_else(|| VoxelNetError::Region(format!("region {region:?} is past field {field}")))?;
    let Some(f) = world
        .resource::<VoxelFollow>()
        .and_then(|v| v.fields.get(&field))
    else {
        return Ok(VoxelFollowState::Unsynced);
    };
    if let Check::Mismatch(what) = f.check {
        return Err(VoxelNetError::Mismatch { field, what });
    }
    Ok(f.regions[i].state)
}

/// Asks the server to apply `edits` to `field`. Checks first, in order, and sends nothing on a
/// refusal: the field is followed (`UnknownField`, `Mismatch`, or `NotSynced` before its
/// descriptor), the validator's checks 2 to 5 with the descriptor's caps clamped to this
/// client's constants (`Refused` with the stable reason), every region touched `Synced`
/// (`NotSynced`), the list's bytes ([`MAX_EDIT_BYTES`], `TooLarge`), then this client's own
/// pixel bucket, a burst of one second against the server's two: `TooLarge` for a cost past the
/// whole bucket, `Budget` when it is short now (refilled by the server ticks heard). Then
/// [`ReplicationClient::send_rpc`], whose own rate limit may refuse it.
///
/// An `Ok` is not delivery. Under sustained heavy loss the server's replication can refuse the
/// request as `RateLimited` (a loss burst lands the requests behind it together); it is then
/// lost with no notice to the caller, and never applied on either end.
pub fn request_edits(
    client: &mut ReplicationClient,
    world: &mut World,
    field: u8,
    edits: &[VoxelEdit],
) -> Result<(), VoxelNetError> {
    let geom = world
        .resource::<VoxelNetFields>()
        .and_then(|f| f.geometry(field).copied())
        .ok_or(VoxelNetError::UnknownField(field))?;
    let follow = world
        .resource_mut::<VoxelFollow>()
        .ok_or(VoxelNetError::UnknownField(field))?;
    let f = follow.fields.get(&field).ok_or(VoxelNetError::NotSynced)?;
    match f.check {
        Check::Waiting => return Err(VoxelNetError::NotSynced),
        Check::Mismatch(what) => return Err(VoxelNetError::Mismatch { field, what }),
        Check::Matched => {}
    }
    check_edits(&geom, &f.caps, edits).map_err(VoxelNetError::Refused)?;
    for e in edits {
        let Some(clipped) = geom.clip(e) else {
            return Err(VoxelNetError::Refused(crate::reasons::OUTSIDE));
        };
        for [rx, ry] in geom.regions_of(clipped) {
            let synced = geom
                .index(rx, ry)
                .is_some_and(|i| matches!(f.regions[i].state, VoxelFollowState::Synced { .. }));
            if !synced {
                return Err(VoxelNetError::NotSynced);
            }
        }
    }
    if encode_edits(edits).len() > MAX_EDIT_BYTES {
        return Err(VoxelNetError::TooLarge);
    }
    let cost = request_cost(&geom, edits);
    let pps = f.pixels_per_s;
    if cost > u64::from(pps) {
        return Err(VoxelNetError::TooLarge);
    }
    let now = client.server_tick().unwrap_or(0);
    let hz = client.server_tick_rate().unwrap_or(60);
    let bucket = follow
        .bucket
        .get_or_insert_with(|| PixelBucket::full(now, pps, hz, 1));
    if bucket.refill(now, pps, hz, 1) < cost {
        return Err(VoxelNetError::Budget);
    }
    client.send_rpc(VoxelEditRequest {
        field,
        edits: NetEdits(edits.to_vec()),
    })?;
    bucket.take(cost, hz);
    Ok(())
}
