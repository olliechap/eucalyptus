//! A client's follow (behind `unfinished-sync`): checks each field's descriptor against the
//! client's own field, tracks each region as `Unsynced` or `Synced { seq }`, applies each
//! region's batches in seq order, and sends the client's own requests.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Entity, QueryState, Resource, SystemDesc, World};
use euc_kernel::App;
use euc_replication::{ReplicationClient, ReplicationPlugin, RpcInbox, RpcReceived};
use euc_voxel_data::{encode_edits, VoxelEdit};

use crate::desc::FieldEntry;
use crate::server::PixelBucket;
use crate::validate::{check_edits, request_cost, EditCaps};
use crate::{
    NetEdits, NetVoxelField, NetVoxelRegion, VoxelEditBatch, VoxelEditRequest, VoxelFollowStats,
    VoxelNetDesc, VoxelNetError, VoxelNetFields, VoxelRegionPage, MAX_EDITS_PER_REQUEST,
    MAX_EDIT_BYTES, MAX_REGION_PIXELS,
};

/// A client's `Tick` system that follows the server's fields.
pub const FOLLOW_SYSTEM: &str = "voxel_net.follow";

/// Where a client's copy of one region stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoxelFollowState {
    /// Not following: never spawned, despawned, edited before this client could follow it, or
    /// past a gap. Nothing is applied; the region shows what it held (its base, unless it was
    /// followed before). VOX-08e catches it up.
    Unsynced,
    /// Assembling a catch-up (VOX-08e); never in VOX-08d.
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
}

impl Default for RegionFollow {
    fn default() -> Self {
        Self {
            proxy: None,
            state: VoxelFollowState::Unsynced,
            applied: false,
            warned: false,
            seen: false,
        }
    }
}

#[derive(Debug)]
struct FieldFollow {
    descriptor: Option<Entity>,
    check: Check,
    caps: EditCaps,
    pixels_per_s: u32,
    regions: Vec<RegionFollow>,
}

/// A client's follow state, a world resource (behind `unfinished-sync`).
#[derive(Debug, Default)]
pub struct VoxelFollow {
    desc: Option<VoxelNetDesc>,
    fields: BTreeMap<u8, FieldFollow>,
    stats: VoxelFollowStats,
    bucket: Option<PixelBucket>,
    descriptors: Vec<(Entity, NetVoxelField)>,
    regions: Vec<(Entity, NetVoxelRegion)>,
    batches: Vec<RpcReceived<VoxelEditBatch>>,
}

impl Resource for VoxelFollow {}

impl VoxelFollow {
    pub fn stats(&self) -> &VoxelFollowStats {
        &self.stats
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

    /// One tick of the follow: the descriptors, then the regions, then the batches and pages
    /// received since the last tick. A tick with nothing new allocates nothing.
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
        if let Some(inbox) = world.resource_mut::<RpcInbox<VoxelRegionPage>>()
            && !inbox.is_empty()
        {
            follow.stats.pages_refused += inbox.drain().count() as u64;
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
            for r in f
                .regions
                .iter_mut()
                .filter(|r| !r.seen && r.proxy.is_some())
            {
                // Left this client's view: it keeps what it holds, but follows nothing.
                r.proxy = None;
                r.state = VoxelFollowState::Unsynced;
            }
        }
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
                        self.stats.gaps += 1;
                        r.state = VoxelFollowState::Unsynced;
                        if !r.warned {
                            r.warned = true;
                            tracing::warn!(
                                field = b.field,
                                region_x = b.region_x,
                                region_y = b.region_y,
                                have = seq,
                                got = b.seq,
                                "a voxel region missed a batch; it is not followed until \
                                 VOX-08e's resync"
                            );
                        }
                        continue;
                    }
                    true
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

/// Adds the follow to a client's app (behind `unfinished-sync`): [`install_voxel_follow`] on the
/// plugin's world. The game runs the world's schedule in `Tick`.
pub fn add_voxel_follow(app: &mut App, plugin: &ReplicationPlugin, desc: VoxelNetDesc) {
    let _ = app;
    let world = Arc::clone(plugin.host().world());
    match world.lock() {
        Ok(mut w) => install_voxel_follow(&mut w, desc),
        Err(_) => tracing::warn!("the voxel follow was not added: the world's lock is poisoned"),
    };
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
