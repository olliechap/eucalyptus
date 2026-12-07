//! The server: stage 2, the drain that applies requests and closes
//! batches, and stage 3, the flush that syncs regions to clients and multicasts batches under the
//! byte pacing.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;
use std::sync::Arc;

use euc_ecs::{Entity, SystemDesc, World};
use euc_kernel::{App, FramePhase};
use euc_replication::{
    NetClass, NetEntity, NetOrigin, NetReplicate, ReplicationError, ReplicationPlugin,
    ReplicationRegistry, ReplicationServer, RpcInbox, RpcReceived, MAX_QUEUED_RPCS,
};
use euc_transport::ConnectionId;
use euc_voxel_data::{encode_chunk_edits, VoxelChunks, VoxelEdit};

use crate::desc::{entry, FieldGeometry};
use crate::reasons::{BUDGET, BUSY};
use crate::validate::{edit_len, request_cost, EditCaps};
use crate::{
    batch_message_bytes, page_message_bytes, NetEdits, NetPage, NetVoxelField, NetVoxelRegion,
    VoxelEditBatch, VoxelEditRequest, VoxelNetDesc, VoxelNetError, VoxelNetField, VoxelNetFields,
    VoxelNetParams, VoxelNetStats, VoxelRegionPage, VoxelResync, CATCHUP_QUEUE_WATERMARK,
    CATCHUP_SLOW_FACTOR, CATCHUP_STALL_SECONDS, EDITS_HEADER_BYTES, FIELD_CLASS,
    MAX_ASSEMBLY_BUFFER_BYTES, MAX_CATCHUP_BYTES_HELD, MAX_CATCHUP_STARTS_PER_FLUSH,
    MAX_EDITS_PER_REQUEST, MAX_EDIT_BYTES, MAX_PAGE_BYTES, MAX_PENDING_EDIT_BYTES,
    MAX_PENDING_EDIT_BYTES_PER_CONNECTION, MAX_TICK_BATCHES, REGION_CLASS,
    SERVER_PIXEL_BURST_SECONDS,
};

/// The server's `Tick` system that drains requests and resyncs.
pub const APPLY_REQUESTS_SYSTEM: &str = "voxel_net.apply_requests";
/// The server's `NetSend` callback that syncs regions and multicasts batches.
pub const FLUSH_CALLBACK: &str = "voxel_net.flush";
/// Before replication's send (order -10) in `NetSend`.
pub const FLUSH_ORDER: i32 = -20;

/// The message bytes a batch costs before its edits: header, fields and the list's header.
const BATCH_BASE_BYTES: u64 = batch_message_bytes(EDITS_HEADER_BYTES);

/// A token bucket of pixels, refilled by ticks in whole units of `1 / hz` of a pixel, so it is
/// exact and deterministic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PixelBucket {
    units: u64,
    last: u64,
}

impl PixelBucket {
    pub fn full(now: u64, per_second: u32, hz: u16, burst: u64) -> Self {
        Self {
            units: Self::cap(per_second, hz, burst),
            last: now,
        }
    }

    fn cap(per_second: u32, hz: u16, burst: u64) -> u64 {
        u64::from(per_second) * u64::from(hz.max(1)) * burst
    }

    /// Refills to `now`; gives the pixels held.
    pub fn refill(&mut self, now: u64, per_second: u32, hz: u16, burst: u64) -> u64 {
        let elapsed = now.saturating_sub(self.last);
        self.units = Self::cap(per_second, hz, burst).min(
            self.units
                .saturating_add(elapsed.saturating_mul(u64::from(per_second))),
        );
        self.last = self.last.max(now);
        self.units / u64::from(hz.max(1))
    }

    /// Takes `pixels`, which [`Self::refill`] said are held.
    pub fn take(&mut self, pixels: u64, hz: u16) {
        self.units = self
            .units
            .saturating_sub(pixels.saturating_mul(u64::from(hz.max(1))));
    }
}

/// A batch the drain is filling.
#[derive(Debug, Default)]
struct OpenBatch {
    edits: Vec<VoxelEdit>,
    /// Its `MVED` bytes so far, header included.
    mved: usize,
    /// The message bytes each sender added, for the per-connection backlog.
    charges: Vec<(ConnectionId, u64)>,
}

/// A closed batch waiting to go.
#[derive(Debug)]
struct Pending {
    seq: u32,
    tick: u64,
    edits: Vec<VoxelEdit>,
    bytes: u64,
    charges: Vec<(ConnectionId, u64)>,
}

#[derive(Debug)]
struct RegionNet {
    entity: Entity,
    net: Option<NetEntity>,
    coord: [u16; 2],
    rect: [u32; 4],
    base_hash: u64,
    seq: u32,
    /// `NetVoxelRegion::edited` as written on the entity.
    edited: bool,
    open: Option<OpenBatch>,
    closed_this_tick: u16,
    pending: VecDeque<Pending>,
}

#[derive(Debug)]
struct FieldNet {
    geom: FieldGeometry,
    fold: u64,
    descriptor: Entity,
    regions: Vec<RegionNet>,
    /// Closed (or open), unsent batch bytes.
    backlog: u64,
    /// The first region's index among every field's, for the synced sets.
    offset: usize,
}

/// One client's catch-up in flight: a region's chunk edits encoded once at `seq` (V15), paged in
/// order.
#[derive(Debug)]
struct CatchUp {
    /// The region's index among every field's.
    g: u32,
    field: u8,
    coord: [u16; 2],
    seq: u32,
    bytes: Vec<u8>,
    pages: u16,
    next: u16,
    /// What the shared cap was charged: the region's bound, before encoding (G1).
    charged: u64,
    /// The last tick a page was queued, or the start.
    progress: u64,
    /// The tick it started, for the slow-reader bound (C2).
    started: u64,
}

/// A client's catch-up row: the one in flight, its byte bucket, the region cursor its next
/// candidate is taken from, and this flush's candidate.
#[derive(Debug)]
struct ClientCatchUp {
    active: Option<CatchUp>,
    /// Bytes × the tick rate, as the edit pacing counts; holds at most one second.
    credit: i64,
    cursor: u32,
    candidate: Option<u32>,
}

/// One request's projection onto one region, while the drain checks "busy".
#[derive(Clone, Copy, Debug)]
struct Projected {
    region: usize,
    mved: usize,
    closes: u64,
}

/// Whether each connection, asked in ascending order, is one of the clients it walks, which
/// come in ascending order too: one merge-walk of the two (VOX-13). Asking the same connection
/// twice in a row gives the same answer.
/// Both orders are debug-asserted: an unordered walk would drop live clients' rows.
struct ClientWalk<I: Iterator<Item = ConnectionId>> {
    clients: std::iter::Peekable<I>,
    last: Option<ConnectionId>,
}

/// Whether every key, in ascending order, is a client: one merge-walk (VOX-13).
fn all_clients(core: &ReplicationServer, mut keys: impl Iterator<Item = ConnectionId>) -> bool {
    let mut w = client_walk(core);
    keys.all(|c| w.has(c))
}

/// A walk over `core`'s clients from the first.
fn client_walk(core: &ReplicationServer) -> ClientWalk<impl Iterator<Item = ConnectionId> + '_> {
    ClientWalk {
        clients: core.clients().peekable(),
        last: None,
    }
}

impl<I: Iterator<Item = ConnectionId>> ClientWalk<I> {
    fn has(&mut self, c: ConnectionId) -> bool {
        debug_assert!(self.last.is_none_or(|l| l <= c), "keys out of order");
        self.last = Some(c);
        while let Some(&x) = self.clients.peek() {
            if x >= c {
                return x == c;
            }
            self.clients.next();
            debug_assert!(
                self.clients.peek().is_none_or(|&y| y > x),
                "ReplicationServer::clients is out of order"
            );
        }
        false
    }
}

/// The server's voxel state, a world resource: every field's regions
/// and their open, closed and waiting batches, the regions synced for each client, the
/// senders' pixel buckets and backlog shares, the byte pacing and the stats. The validator reads
/// it as the previous tick left it.
#[derive(Debug, Default)]
pub struct VoxelNetServer {
    desc: Option<VoxelNetDesc>,
    params: VoxelNetParams,
    budget_kbps_avg: u32,
    warned_clamp: bool,
    tick_rate: u16,
    classes: Option<(NetClass, NetClass)>,
    fields: BTreeMap<u8, FieldNet>,
    regions: usize,
    /// One bit a region (every field's, by `offset`) for each client.
    synced: BTreeMap<ConnectionId, Vec<u64>>,
    /// Every region with a `NetEntity`, as (net, its index among every field's), sorted by net:
    /// the sync pass merge-walks it against [`ReplicationServer::multicast_reached`] (VOX-12).
    /// Rebuilt only when a region gains its net.
    by_net: Vec<(NetEntity, u32)>,
    /// One bit a region, by `offset`: [`RegionNet::edited`], for the sync pass.
    edited: Vec<u64>,
    /// Each client's catch-up row (VOX-08e).
    catchups: BTreeMap<ConnectionId, ClientCatchUp>,
    /// The catch-up bytes charged over every client, at most [`MAX_CATCHUP_BYTES_HELD`].
    held: u64,
    /// The client whose turn it is to start a catch-up (G1's fair admission).
    turn: Option<ConnectionId>,
    /// The regions a batch was multicast for in the last flush (G3).
    multicast_last: Vec<u32>,
    warned_catchup_clamp: bool,
    /// The largest region's `ChunkRegion::max_encoded_len` over every field: the longest
    /// catch-up, for [`Self::check_rate`]'s buffer warning (VOX-14).
    max_region_bytes: u64,
    warned_buffer: bool,
    buckets: BTreeMap<ConnectionId, PixelBucket>,
    conn_backlog: BTreeMap<ConnectionId, u64>,
    last_logged: BTreeMap<ConnectionId, u64>,
    /// The byte pacing's credit, in bytes × the tick rate.
    credit: i64,
    cursor: usize,
    descriptors_dirty: bool,
    stats: VoxelNetStats,
    /// Regions with an open batch, and regions that closed one this tick.
    open: Vec<(u8, usize)>,
    touched: Vec<(u8, usize)>,
    projected: Vec<Projected>,
    requests: Vec<RpcReceived<VoxelEditRequest>>,
    writes: Vec<(Entity, NetVoxelRegion)>,
    /// The replay keyframe source's encodings, reused while a region's seq is unchanged so a
    /// keyframe does not encode every edited region again (REPL-41 R8). Only the regions the
    /// last keyframe wrote, so within the source's cap.
    keyframe_cache: std::sync::Mutex<crate::keyframe::KeyframeCache>,
}

impl euc_ecs::Resource for VoxelNetServer {}

impl VoxelNetServer {
    /// Installs the server in `world`: the [`VoxelNetServer`] resource, with every field already
    /// in its [`VoxelNetFields`] given its descriptor and region entities, and the
    /// [`APPLY_REQUESTS_SYSTEM`] system. `registry` must hold [`crate::register_voxel_replication`]'s
    /// classes; `budget_kbps_avg` is `repl.budget_kbps_avg`, which caps `voxel.net_edits_kbps`
    /// at half of it; `tick_rate` is the server's. A core driven directly calls
    /// [`flush_voxel_server`] before each send; [`add_voxel_server`] adds both to an app.
    pub fn install(
        world: &mut World,
        registry: &ReplicationRegistry,
        desc: VoxelNetDesc,
        params: VoxelNetParams,
        budget_kbps_avg: u32,
        tick_rate: u16,
    ) -> Result<(), VoxelNetError> {
        if world.resource::<VoxelNetServer>().is_some() {
            return Err(VoxelNetError::Region(
                "the voxel server is installed".into(),
            ));
        }
        let class = |name: &str| {
            registry.class(name).ok_or_else(|| {
                VoxelNetError::Region(format!(
                    "the registry has no {name} class: call register_voxel_replication"
                ))
            })
        };
        let classes = (class(REGION_CLASS)?, class(FIELD_CLASS)?);
        let held = world
            .resource_mut::<VoxelNetFields>()
            .map(VoxelNetFields::take_entries)
            .unwrap_or_default();
        if world.resource::<VoxelNetFields>().is_none() {
            world.insert_resource(VoxelNetFields::new());
        }
        let mut server = Self {
            desc: Some(desc),
            params: clamp_params(params),
            budget_kbps_avg,
            tick_rate: tick_rate.max(1),
            classes: Some(classes),
            ..Self::default()
        };
        server.check_rate();
        world.insert_resource(server);
        for (_, e) in held {
            Self::add_entry(world, e.field, e.chunks)?;
        }
        world.add_system_with(
            SystemDesc {
                name: APPLY_REQUESTS_SYSTEM,
                reads: &[],
                writes: &[],
            },
            apply_requests,
        );
        Ok(())
    }

    /// Adds a field to the server in `world`: into its [`VoxelNetFields`] (refused as
    /// [`VoxelNetFields::insert`] refuses), with its descriptor and region entities. Refuses
    /// chunks that already hold edits: a server's field is its base and the batches after it.
    pub fn add_field(
        world: &mut World,
        field: VoxelNetField,
        chunks: VoxelChunks,
    ) -> Result<(), VoxelNetError> {
        if world.resource::<VoxelNetServer>().is_none() {
            return Err(VoxelNetError::Region(
                "the voxel server is not installed".into(),
            ));
        }
        Self::add_entry(world, field, chunks)
    }

    fn add_entry(
        world: &mut World,
        field: VoxelNetField,
        chunks: VoxelChunks,
    ) -> Result<(), VoxelNetError> {
        let Some(server) = world.resource::<VoxelNetServer>() else {
            return Err(VoxelNetError::Region(
                "the voxel server is not installed".into(),
            ));
        };
        let (Some(desc), Some((region_class, field_class))) = (server.desc, server.classes) else {
            return Err(VoxelNetError::Region(
                "the voxel server is not installed".into(),
            ));
        };
        if chunks.edited_chunks().next().is_some() {
            return Err(VoxelNetError::Region(format!(
                "field {}: the chunks hold edits; add the base and replicate the edits",
                field.id
            )));
        }
        if world
            .resource::<VoxelNetFields>()
            .is_some_and(|f| f.entry(field.id).is_some())
        {
            return Err(VoxelNetError::Region(format!(
                "field {} is already registered",
                field.id
            )));
        }
        let e = entry(&desc, field, chunks)?;
        let descriptor = world.spawn();
        let _ = world.insert(
            descriptor,
            NetReplicate {
                class: field_class,
                template: None,
            },
        );
        let mut regions = Vec::with_capacity(e.geom.region_count());
        let mut max_region_bytes = 0;
        for i in 0..e.geom.region_count() {
            let coord = e.geom.coord(i);
            let rect = e.geom.rect(coord[0], coord[1]);
            if let Ok(r) = e.chunks.region(rect) {
                max_region_bytes = max_region_bytes.max(r.max_encoded_len() as u64);
            }
            let entity = world.spawn();
            let _ = world.insert(
                entity,
                NetReplicate {
                    class: region_class,
                    template: None,
                },
            );
            let _ = world.insert(entity, NetOrigin(e.centre(i)));
            let region = RegionNet {
                entity,
                net: None,
                coord,
                rect,
                base_hash: e.region_hashes[i],
                seq: 0,
                edited: false,
                open: None,
                closed_this_tick: 0,
                pending: VecDeque::new(),
            };
            let _ = world.insert(entity, region.component(field.id));
            regions.push(region);
        }
        let Some(server) = world.resource_mut::<VoxelNetServer>() else {
            return Err(VoxelNetError::Region(
                "the voxel server is not installed".into(),
            ));
        };
        let net = FieldNet {
            geom: e.geom,
            fold: e.fold,
            descriptor,
            regions,
            backlog: 0,
            offset: server.regions,
        };
        server.regions += net.regions.len();
        server.max_region_bytes = server.max_region_bytes.max(max_region_bytes);
        server.check_rate();
        let words = server.regions.div_ceil(64);
        for bits in server.synced.values_mut() {
            bits.resize(words, 0);
        }
        server.edited.resize(words, 0);
        let descriptor_value = server.descriptor(field.id, &net);
        server.fields.insert(field.id, net);
        let _ = world.insert(descriptor, descriptor_value);
        let Some(fields) = world.resource_mut::<VoxelNetFields>() else {
            return Err(VoxelNetError::Region("the voxel fields are gone".into()));
        };
        fields.put_entry(e);
        Ok(())
    }

    /// The caps in force.
    pub fn params(&self) -> VoxelNetParams {
        self.params
    }

    /// Changes the caps (a setting changed); each descriptor carries them from the next send.
    pub fn set_params(&mut self, params: VoxelNetParams) {
        self.params = clamp_params(params);
        self.descriptors_dirty = true;
        self.check_rate();
    }

    /// Changes `repl.budget_kbps_avg`, which caps the edit pacing at half of it.
    pub fn set_budget_kbps_avg(&mut self, kbps: u32) {
        self.budget_kbps_avg = kbps;
        self.check_rate();
    }

    /// The edit pacing in force, in KB a second: `voxel.net_edits_kbps`, at most half of
    /// `repl.budget_kbps_avg` less the catch-up's 1 KB/s floor (and at least 1).
    pub fn edits_kbps(&self) -> u32 {
        self.params
            .edits_kbps
            .min((self.budget_kbps_avg / 2).saturating_sub(1))
            .max(1)
    }

    /// The catch-up pacing in force for each client, in KB a second: `voxel.net_catchup_kbps`,
    /// at most what half of `repl.budget_kbps_avg` leaves after the edits, and at least 1 KB/s
    /// (one page a second). The two sum to at most half the budget at every budget the setting
    /// allows (8 and up; V-T13).
    pub fn catchup_kbps(&self) -> u32 {
        self.params
            .catchup_kbps
            .min((self.budget_kbps_avg / 2).saturating_sub(self.edits_kbps()))
            .max(1)
    }

    /// The catch-up bytes charged now, over every client (G1).
    pub fn catchup_bytes_held(&self) -> u64 {
        self.held
    }

    /// `conn`'s catch-up in flight: its field, region, seq, next page and page count.
    pub fn catch_up(&self, conn: ConnectionId) -> Option<(u8, [u16; 2], u32, u16, u16)> {
        let c = self.catchups.get(&conn)?.active.as_ref()?;
        Some((c.field, c.coord, c.seq, c.next, c.pages))
    }

    /// The bytes of `conn`'s catch-up in flight, encoded once at its seq: for the one-snapshot
    /// test (V15).
    #[doc(hidden)]
    pub fn catch_up_bytes(&self, conn: ConnectionId) -> Option<&[u8]> {
        Some(&self.catchups.get(&conn)?.active.as_ref()?.bytes)
    }

    fn check_rate(&mut self) {
        if self.params.catchup_kbps > self.catchup_kbps() && !self.warned_catchup_clamp {
            self.warned_catchup_clamp = true;
            tracing::warn!(
                catchup_kbps = self.params.catchup_kbps,
                budget_kbps_avg = self.budget_kbps_avg,
                "voxel.net_catchup_kbps and the edits are over half of repl.budget_kbps_avg; \
                 catch-ups are paced at {} KB/s",
                self.catchup_kbps()
            );
        }
        if self.params.edits_kbps > self.edits_kbps() && !self.warned_clamp {
            self.warned_clamp = true;
            tracing::warn!(
                edits_kbps = self.params.edits_kbps,
                budget_kbps_avg = self.budget_kbps_avg,
                "voxel.net_edits_kbps is over half of repl.budget_kbps_avg; the edits are paced \
                 at {} KB/s",
                self.edits_kbps()
            );
        }
        if !self.warned_buffer && !self.buffer_covers_rates() {
            self.warned_buffer = true;
            self.stats.catchup_buffer_warnings += 1;
            tracing::warn!(
                edits_kbps = self.edits_kbps(),
                catchup_kbps = self.catchup_kbps(),
                region_bytes = self.max_region_bytes,
                "voxel.net_edits_kbps is too high against voxel.net_catchup_kbps for a client's \
                 catch-up buffer ({} bytes): a region this large may resync again and again \
                 under a steady edit stream",
                MAX_ASSEMBLY_BUFFER_BYTES
            );
        }
    }

    /// Whether a client's [`MAX_ASSEMBLY_BUFFER_BYTES`] holds the batches that can arrive during
    /// the longest catch-up at the clamped rates (VOX-14): a catch-up of `B` message bytes at
    /// `c` overlaps at most `B × e / c` of batches at `e`, plus one tick group
    /// ([`MAX_TICK_BATCHES`] batches of [`MAX_EDIT_BYTES`]).
    fn buffer_covers_rates(&self) -> bool {
        let b = self.max_region_bytes;
        let pages = b.div_ceil(MAX_PAGE_BYTES as u64);
        let catchup = b + pages * page_message_bytes(0);
        let group = u64::from(MAX_TICK_BATCHES) * batch_message_bytes(MAX_EDIT_BYTES);
        let overlap =
            (catchup * u64::from(self.edits_kbps())).div_ceil(u64::from(self.catchup_kbps()));
        overlap + group <= MAX_ASSEMBLY_BUFFER_BYTES
    }

    /// The server's tick rate, which the pixel buckets refill by.
    pub fn set_tick_rate(&mut self, hz: u16) {
        self.tick_rate = hz.max(1);
    }

    pub fn stats(&self) -> &VoxelNetStats {
        &self.stats
    }

    /// Whether region `region` of `field` is synced for `conn`: the client holds it and follows
    /// its stream, as of the last flush.
    pub fn is_synced(&self, conn: ConnectionId, field: u8, region: [u16; 2]) -> bool {
        let Some(f) = self.fields.get(&field) else {
            return false;
        };
        let Some(i) = f.geom.index(region[0], region[1]) else {
            return false;
        };
        self.synced
            .get(&conn)
            .is_some_and(|bits| bit(bits, f.offset + i))
    }

    /// Region `region` of `field`'s seq: its last closed batch.
    pub fn seq(&self, field: u8, region: [u16; 2]) -> Option<u32> {
        let f = self.fields.get(&field)?;
        Some(f.regions[f.geom.index(region[0], region[1])?].seq)
    }

    /// The closed, unsent batch bytes of `field` (V10).
    pub fn backlog(&self, field: u8) -> Option<u64> {
        self.fields.get(&field).map(|f| f.backlog)
    }

    /// The closed, unsent batch bytes `conn` added (R3).
    pub fn connection_backlog(&self, conn: ConnectionId) -> u64 {
        self.conn_backlog.get(&conn).copied().unwrap_or(0)
    }

    /// Closed batches waiting to go, over every field.
    pub fn waiting_batches(&self) -> usize {
        self.fields
            .values()
            .flat_map(|f| &f.regions)
            .map(|r| r.pending.len())
            .sum()
    }

    /// The connections the server keeps a row for: a synced set, a pixel bucket, a backlog share,
    /// a log time or a stats row. Each goes when its connection does.
    pub fn connection_rows(&self) -> usize {
        self.synced.len()
            + self.buckets.len()
            + self.conn_backlog.len()
            + self.last_logged.len()
            + self.stats.rejected.len()
    }

    /// The field's region `region` entity.
    pub fn region_entity(&self, field: u8, region: [u16; 2]) -> Option<Entity> {
        let f = self.fields.get(&field)?;
        Some(f.regions[f.geom.index(region[0], region[1])?].entity)
    }

    /// The field's descriptor entity.
    pub fn descriptor_entity(&self, field: u8) -> Option<Entity> {
        self.fields.get(&field).map(|f| f.descriptor)
    }

    /// Sets a region's seq, for a test of the seq's cap.
    #[doc(hidden)]
    pub fn force_seq(&mut self, field: u8, region: [u16; 2], seq: u32) {
        if let Some(f) = self.fields.get_mut(&field)
            && let Some(i) = f.geom.index(region[0], region[1])
        {
            f.regions[i].seq = seq;
        }
    }

    /// Holds every region of `field` synced for `conn`, as the sync pass would for a client that
    /// reaches them all: the `server_rpc` fuzz target's fixture, so its inputs reach the drain.
    #[doc(hidden)]
    pub fn force_synced(&mut self, conn: ConnectionId, field: u8) {
        let words = self.regions.div_ceil(64);
        let Some(f) = self.fields.get(&field) else {
            return;
        };
        let bits = self.synced.entry(conn).or_insert_with(|| vec![0; words]);
        for i in 0..f.geom.region_count() {
            set_bit(bits, f.offset + i, true);
        }
    }

    /// The field's geometry and the caps the validator checks.
    pub(crate) fn check_view(&self, field: u8) -> Option<(&FieldGeometry, EditCaps)> {
        let f = self.fields.get(&field)?;
        Some((
            &f.geom,
            EditCaps {
                max_edits_per_request: self.params.max_edits_per_request,
                max_edit_area: self.params.max_edit_area,
            },
        ))
    }

    fn descriptor(&self, id: u8, f: &FieldNet) -> NetVoxelField {
        NetVoxelField {
            field: id,
            width: f.geom.width,
            height: f.geom.height,
            chunk_size: f.geom.chunk_size as u16,
            region_chunks: f.geom.region_chunks,
            texels: f.geom.texels,
            max_edits_per_request: self.params.max_edits_per_request as u8,
            max_edit_area: self.params.max_edit_area,
            pixels_per_s: self.params.pixels_per_s,
            base_hash: f.fold as i64,
        }
    }

    /// Counts a drain refusal and logs it at most once a second per connection.
    fn refuse(&mut self, from: ConnectionId, reason: &'static str, tick: u64) {
        *self.stats.rejected.entry((from, reason)).or_insert(0) += 1;
        let hz = u64::from(self.tick_rate);
        let last = self.last_logged.get(&from).copied();
        if last.is_none_or(|t| tick >= t + hz) {
            self.last_logged.insert(from, tick);
            tracing::info!(
                connection = from.0,
                reason,
                "a voxel edit request was refused by the drain"
            );
        }
    }

    /// The drain's checks of one request ("busy" first, then the budget) and, if it passes, its
    /// charge. `None` when refused.
    fn admit(&mut self, req: &RpcReceived<VoxelEditRequest>) -> Option<()> {
        let (from, tick, id) = (req.from, req.tick, req.rpc.field);
        let edits = &req.rpc.edits.0;
        let f = self.fields.get(&id)?;
        let geom = f.geom;
        // Busy (R3): the worst case of the request's bytes, then each region's batches and seq.
        self.projected.clear();
        let mut worst = 0u64;
        for e in edits {
            let len = edit_len(e);
            let Some(clipped) = geom.clip(e) else {
                continue;
            };
            for [rx, ry] in geom.regions_of(clipped) {
                let Some(i) = geom.index(rx, ry) else {
                    continue;
                };
                worst += len as u64;
                let p = match self.projected.iter_mut().find(|p| p.region == i) {
                    Some(p) => p,
                    None => {
                        worst += BATCH_BASE_BYTES;
                        let r = &f.regions[i];
                        self.projected.push(Projected {
                            region: i,
                            mved: r.open.as_ref().map_or(EDITS_HEADER_BYTES, |o| o.mved),
                            closes: 0,
                        });
                        self.projected.last_mut()?
                    }
                };
                if p.mved + len > MAX_EDIT_BYTES {
                    p.closes += 1;
                    p.mved = EDITS_HEADER_BYTES;
                }
                p.mved += len;
            }
        }
        let busy = f.backlog + worst > MAX_PENDING_EDIT_BYTES
            || self.connection_backlog(from) + worst > MAX_PENDING_EDIT_BYTES_PER_CONNECTION
            || self.projected.iter().any(|p| {
                let r = &f.regions[p.region];
                u64::from(r.closed_this_tick) + p.closes + 1 > u64::from(MAX_TICK_BATCHES)
                    || u64::from(r.seq) + p.closes + 1 > u64::from(u32::MAX)
            });
        if busy {
            self.refuse(from, BUSY, tick);
            return None;
        }
        // The budget, charged only to a request that is not busy.
        let cost = request_cost(&geom, edits);
        let (pps, hz) = (self.params.pixels_per_s, self.tick_rate);
        let bucket = self
            .buckets
            .entry(from)
            .or_insert_with(|| PixelBucket::full(tick, pps, hz, SERVER_PIXEL_BURST_SECONDS));
        if bucket.refill(tick, pps, hz, SERVER_PIXEL_BURST_SECONDS) < cost {
            self.refuse(from, BUDGET, tick);
            return None;
        }
        bucket.take(cost, hz);
        Some(())
    }

    /// Appends an accepted request's edits to the open batch of each region each touches.
    fn append(&mut self, req: &RpcReceived<VoxelEditRequest>) {
        let (from, tick, id) = (req.from, req.tick, req.rpc.field);
        let Some(f) = self.fields.get_mut(&id) else {
            return;
        };
        let geom = f.geom;
        let mut added = 0u64;
        for e in &req.rpc.edits.0 {
            let len = edit_len(e);
            let Some(clipped) = geom.clip(e) else {
                continue;
            };
            for [rx, ry] in geom.regions_of(clipped) {
                let Some(i) = geom.index(rx, ry) else {
                    continue;
                };
                let r = &mut f.regions[i];
                if r.open
                    .as_ref()
                    .is_some_and(|o| o.mved + len > MAX_EDIT_BYTES)
                {
                    close(r, tick, &mut self.touched, id, i);
                }
                let open = r.open.get_or_insert_with(|| {
                    self.open.push((id, i));
                    added += BATCH_BASE_BYTES;
                    OpenBatch {
                        edits: Vec::new(),
                        mved: EDITS_HEADER_BYTES,
                        charges: vec![(from, BATCH_BASE_BYTES)],
                    }
                });
                open.edits.push(*e);
                open.mved += len;
                charge(&mut open.charges, from, len as u64);
                added += len as u64;
            }
        }
        f.backlog += added;
        *self.conn_backlog.entry(from).or_insert(0) += added;
    }

    /// A [`VoxelResync`] the validator passed (V3). Honoured only when the region is synced for
    /// the sender at the drain and is not its catch-up in flight: the bit means the region was
    /// reached at the last walk, and the next walk unsyncs it if it no longer is. Honouring
    /// clears the bit, so the next flush's walk makes the region a catch-up candidate. Anything
    /// else (not synced, the catch-up in flight, a region never sent) is ignored and counted,
    /// never a refusal. `have` is the client's and is not read.
    fn resync(&mut self, from: ConnectionId, rpc: &VoxelResync) {
        self.stats.resyncs += 1;
        let g = self.fields.get(&rpc.field).and_then(|f| {
            f.geom
                .index(rpc.region_x, rpc.region_y)
                .map(|i| (f.offset + i) as u32)
        });
        let in_flight = self
            .catchups
            .get(&from)
            .and_then(|r| r.active.as_ref())
            .map(|a| a.g);
        match (g, self.synced.get_mut(&from)) {
            (Some(g), Some(bits)) if bit(bits, g as usize) && in_flight != Some(g) => {
                set_bit(bits, g as usize, false);
                self.stats.resyncs_honoured += 1;
            }
            _ => self.stats.resyncs_ignored += 1,
        }
    }

    /// Closes every open batch, at the end of the drain.
    fn close_open(&mut self, tick: u64) {
        for (id, i) in std::mem::take(&mut self.open) {
            if let Some(f) = self.fields.get_mut(&id) {
                close(&mut f.regions[i], tick, &mut self.touched, id, i);
            }
        }
    }
}

impl RegionNet {
    fn component(&self, field: u8) -> NetVoxelRegion {
        let [x, y, w, h] = self.rect;
        NetVoxelRegion {
            field,
            region_x: self.coord[0],
            region_y: self.coord[1],
            rect_x: x,
            rect_y: y,
            rect_w: w,
            rect_h: h,
            base_hash: self.base_hash as i64,
            edited: self.edited,
        }
    }
}

fn clamp_params(mut p: VoxelNetParams) -> VoxelNetParams {
    p.max_edits_per_request = p.max_edits_per_request.clamp(1, MAX_EDITS_PER_REQUEST);
    p.max_edit_area = p.max_edit_area.max(1);
    p.pixels_per_s = p.pixels_per_s.max(1);
    p.edits_kbps = p.edits_kbps.max(1);
    p.catchup_kbps = p.catchup_kbps.max(1);
    p
}

fn charge(charges: &mut Vec<(ConnectionId, u64)>, from: ConnectionId, bytes: u64) {
    match charges.iter_mut().find(|(c, _)| *c == from) {
        Some((_, b)) => *b += bytes,
        None if bytes > 0 => charges.push((from, bytes)),
        None => {}
    }
}

impl VoxelNetServer {
    /// Writes every edited region's chunk edits at its seq into a replay keyframe (REPL-41):
    /// fields by id, regions by index; a region whose pages do not fit what is left of the
    /// source's cap is left out whole. The chunks hold exactly each region's state at its seq,
    /// since the drain closed every open batch before the send that records.
    pub(crate) fn keyframe_regions(
        &self,
        fields: &VoxelNetFields,
        out: &mut euc_replication::KeyframeOut,
    ) {
        let Ok(mut cache) = self.keyframe_cache.lock() else {
            return;
        };
        // What the last keyframe wrote; a region not written again this time is dropped.
        let mut last = std::mem::take(&mut *cache);
        for (&id, f) in &self.fields {
            let Some(chunks) = fields.chunks(id) else {
                continue;
            };
            for (i, r) in f.regions.iter().enumerate() {
                if r.seq == 0 {
                    continue;
                }
                let region = crate::keyframe::CachedRegion {
                    index: (f.offset + i) as u32,
                    field: id,
                    coord: r.coord,
                    seq: r.seq,
                };
                crate::keyframe::write_cached_region(&mut last, &mut cache, out, region, || {
                    let region = chunks.region(r.rect).ok()?;
                    encode_chunk_edits(&region, &chunks.region_edits(&region)).ok()
                });
            }
        }
    }
}

/// Closes a region's open batch with the next seq.
fn close(r: &mut RegionNet, tick: u64, touched: &mut Vec<(u8, usize)>, id: u8, i: usize) {
    let Some(open) = r.open.take() else {
        return;
    };
    // The drain refuses a request that would pass `u32::MAX` ("busy"), so this never wraps.
    r.seq = r.seq.saturating_add(1);
    if r.closed_this_tick == 0 {
        touched.push((id, i));
    }
    r.closed_this_tick += 1;
    r.pending.push_back(Pending {
        seq: r.seq,
        tick,
        bytes: batch_message_bytes(open.mved),
        edits: open.edits,
        charges: open.charges,
    });
}

fn bit(bits: &[u64], i: usize) -> bool {
    bits.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
}

fn set_bit(bits: &mut [u64], i: usize, on: bool) {
    if let Some(w) = bits.get_mut(i / 64) {
        if on {
            *w |= 1 << (i % 64);
        } else {
            *w &= !(1 << (i % 64));
        }
    }
}

/// Stage 2, the [`APPLY_REQUESTS_SYSTEM`] system: drains the [`VoxelEditRequest`] inbox in
/// arrival order, refusing each as `"busy"` or `"budget"` or applying it whole to the field and
/// appending its edits to the open batch of every region it touches; then closes every open
/// batch with its seq, and drains and counts the [`VoxelResync`] inbox. A tick with nothing to
/// drain allocates nothing.
pub fn apply_requests(world: &mut World) {
    let Some(mut server) = world.resource_mut::<VoxelNetServer>().map(std::mem::take) else {
        return;
    };
    for (id, i) in server.touched.drain(..) {
        if let Some(f) = server.fields.get_mut(&id) {
            f.regions[i].closed_this_tick = 0;
        }
    }
    if let Some(inbox) = world.resource_mut::<RpcInbox<VoxelEditRequest>>()
        && !inbox.is_empty()
    {
        server.requests.extend(inbox.drain());
    }
    let mut requests = std::mem::take(&mut server.requests);
    let mut last_tick = None;
    for req in requests.drain(..) {
        last_tick = Some(req.tick);
        if server.admit(&req).is_none() {
            continue;
        }
        server.stats.accepted += 1;
        if let Some(fields) = world.resource_mut::<VoxelNetFields>()
            && let Some(f) = fields.entry_mut(req.rpc.field)
        {
            for e in &req.rpc.edits.0 {
                f.chunks.apply(e);
            }
        }
        server.append(&req);
    }
    server.requests = requests;
    if let Some(tick) = last_tick {
        server.close_open(tick);
    }
    if let Some(inbox) = world.resource_mut::<RpcInbox<VoxelResync>>()
        && !inbox.is_empty()
    {
        for r in inbox.drain() {
            server.resync(r.from, &r.rpc);
        }
    }
    if let Some(slot) = world.resource_mut::<VoxelNetServer>() {
        *slot = server;
    }
}

/// Gives the drain `requests` and then `resyncs` as one tick's arrivals, which the validator
/// has already passed, and runs it: the `server_rpc` fuzz target's voxel entry, after
/// `euc_replication::fuzz::server_rpc` has run the validator. Not for games.
#[doc(hidden)]
pub fn server_arrivals(
    world: &mut World,
    tick: u64,
    requests: &[(ConnectionId, VoxelEditRequest)],
    resyncs: &[(ConnectionId, VoxelResync)],
) {
    if let Some(server) = world.resource_mut::<VoxelNetServer>() {
        server
            .requests
            .extend(requests.iter().cloned().map(|(from, rpc)| RpcReceived {
                from,
                rpc,
                tick,
                about: None,
            }));
    }
    apply_requests(world);
    if let Some(server) = world.resource_mut::<VoxelNetServer>() {
        for (from, rpc) in resyncs {
            server.resync(*from, rpc);
        }
    }
}

/// Stage 3, the flush, before replication's send of `tick` (a core driven directly calls it
/// right before `ReplicationServer::send`; [`add_voxel_server`] runs it in `NetSend`). Does
/// nothing for a tick already sent, as the send does. In order:
/// 1. a client whose queue is full has every region the last flush multicast for unsynced (G3);
/// 2. the sync pass: a region reached for a client ([`ReplicationServer::multicast_reached`])
///    and not synced becomes synced if it was never edited at the last send; one synced and no
///    longer reached is unsynced; one reached, unsynced and edited is a catch-up candidate;
/// 3. the catch-ups: started under the shared cap with clients taking turns, then paged in
///    order (VOX-08e);
/// 4. the batches: from a round-robin cursor, each region's closed batches of one tick go out in
///    seq order through `multicast`, while the byte pacing is not in debt. A full multicast queue
///    makes them wait, in order (`RpcQueueFull` is never a drop);
/// 5. `edited` is set on regions that closed their first batch, after the pass;
/// 6. the chunks' dirty sets are cleared (a server never meshes), and the rows of connections
///    that are gone are pruned.
///
/// A flush with nothing to send, and one where every catch-up waits, allocates nothing.
pub fn flush_voxel_server(core: &mut ReplicationServer, world: &mut World, tick: u64) {
    if core.last_send_tick().is_some_and(|t| tick <= t) {
        return;
    }
    let Some(mut server) = world.resource_mut::<VoxelNetServer>().map(std::mem::take) else {
        return;
    };
    server.flush(core, world.resource::<VoxelNetFields>(), tick);
    let mut writes = std::mem::take(&mut server.writes);
    for (entity, value) in writes.drain(..) {
        let _ = world.insert(entity, value);
    }
    server.writes = writes;
    if std::mem::take(&mut server.descriptors_dirty) {
        let values: Vec<(Entity, NetVoxelField)> = server
            .fields
            .iter()
            .map(|(&id, f)| (f.descriptor, server.descriptor(id, f)))
            .collect();
        for (entity, value) in values {
            let _ = world.insert(entity, value);
        }
    }
    if let Some(fields) = world.resource_mut::<VoxelNetFields>() {
        for f in fields.entries_mut() {
            f.chunks.clear_dirty();
        }
    }
    if let Some(slot) = world.resource_mut::<VoxelNetServer>() {
        *slot = server;
    }
}

impl VoxelNetServer {
    fn flush(&mut self, core: &mut ReplicationServer, fields: Option<&VoxelNetFields>, tick: u64) {
        let mut gained = false;
        for f in self.fields.values_mut() {
            for r in f.regions.iter_mut().filter(|r| r.net.is_none()) {
                r.net = core.net_entity(r.entity);
                gained |= r.net.is_some();
            }
        }
        if gained {
            self.index_nets();
        }
        self.prune(core);
        self.unsync_on_full_queue(core);
        self.sync_pass(core);
        if let Some(fields) = fields {
            self.start_catch_ups(core, fields, tick);
        }
        self.page_catch_ups(core, tick);
        self.send_batches(core, tick);
        for (&id, f) in self.fields.iter_mut() {
            for (i, r) in f.regions.iter_mut().enumerate() {
                if r.seq == 0 || r.edited {
                    continue;
                }
                r.edited = true;
                set_bit(&mut self.edited, f.offset + i, true);
                self.writes.push((r.entity, r.component(id)));
            }
        }
    }

    /// Drops the rows of connections that are no longer clients. Every map is keyed in ascending
    /// `ConnectionId` order, as [`ReplicationServer::clients`] yields them, so each is one
    /// merge-walk against the clients, allocating nothing (VOX-13).
    fn prune(&mut self, core: &ReplicationServer) {
        let walk = || client_walk(core);
        if all_clients(core, self.synced.keys().copied())
            && all_clients(core, self.catchups.keys().copied())
            && all_clients(core, self.buckets.keys().copied())
            && all_clients(core, self.conn_backlog.keys().copied())
            && all_clients(core, self.last_logged.keys().copied())
            && all_clients(core, self.stats.rejected.keys().map(|(c, _)| *c))
        {
            return;
        }
        let mut w = walk();
        self.synced.retain(|c, _| w.has(*c));
        let mut freed = 0;
        let mut w = walk();
        self.catchups.retain(|c, row| {
            let keep = w.has(*c);
            if !keep && let Some(a) = &row.active {
                freed += a.charged;
            }
            keep
        });
        self.held -= freed;
        if self.turn.is_some_and(|t| !core.clients().any(|x| x == t)) {
            self.turn = None;
        }
        let mut w = walk();
        self.buckets.retain(|c, _| w.has(*c));
        let mut w = walk();
        self.conn_backlog.retain(|c, _| w.has(*c));
        let mut w = walk();
        self.last_logged.retain(|c, _| w.has(*c));
        let mut w = walk();
        self.stats.rejected.retain(|(c, _), _| w.has(*c));
    }

    /// Rebuilds [`Self::by_net`] from every region's net.
    fn index_nets(&mut self) {
        self.by_net.clear();
        for f in self.fields.values() {
            for (i, r) in f.regions.iter().enumerate() {
                if let Some(net) = r.net {
                    self.by_net.push((net, (f.offset + i) as u32));
                }
            }
        }
        self.by_net.sort_unstable();
    }

    /// G3: replication drops a client's reliable multicast copy only when its queue is already
    /// full, and nothing shrinks the queue before the next send. So a client whose queue is full
    /// at this flush may have missed any batch the last flush multicast: those regions are
    /// unsynced for it, and a catch-up follows once its queue drains. Conservative, and it needs
    /// nothing from replication but `queued_rpcs`.
    ///
    /// The region a client is being caught up on is not synced, but its batches above the
    /// catch-up's seq go to the client's buffer, so a dropped one would leave the client
    /// `Synced` one batch behind once the catch-up loads (#878 review C1). That catch-up is
    /// abandoned instead: its bytes are freed, the region stays unsynced, and a fresh catch-up
    /// follows once the queue drains.
    fn unsync_on_full_queue(&mut self, core: &ReplicationServer) {
        if self.multicast_last.is_empty() {
            return;
        }
        for (conn, bits) in self.synced.iter_mut() {
            if core.queued_rpcs(*conn) != Some(MAX_QUEUED_RPCS) {
                continue;
            }
            for &g in &self.multicast_last {
                if bit(bits, g as usize) {
                    set_bit(bits, g as usize, false);
                    self.stats.unsynced_on_full_queue += 1;
                }
            }
        }
        for (conn, row) in self.catchups.iter_mut() {
            let Some(a) = &row.active else {
                continue;
            };
            if core.queued_rpcs(*conn) != Some(MAX_QUEUED_RPCS)
                || !self.multicast_last.contains(&a.g)
            {
                continue;
            }
            self.held -= a.charged;
            row.active = None;
            self.stats.catchups_unsynced_on_full_queue += 1;
        }
    }

    /// Stage 3.1, keyed on what multicast reaches (V4): for each client, one merge-walk of the
    /// regions sorted by net against [`ReplicationServer::multicast_reached`], which is sorted
    /// too and holds other entities besides regions (VOX-12). A region with no net yet is never
    /// reached, so it was never synced and is left alone. Reached, not synced and never edited:
    /// synced. Synced and not reached: unsynced. Reached, not synced and edited: a catch-up
    /// candidate (VOX-08e), the first at or after the client's region cursor, wrapping. A
    /// catch-up whose region is no longer reached is abandoned. Allocates nothing but a new
    /// client's rows.
    fn sync_pass(&mut self, core: &ReplicationServer) {
        let words = self.regions.div_ceil(64);
        let total = self.regions.max(1) as u32;
        for conn in core.clients() {
            let Some(mut reached) = core.multicast_reached(conn) else {
                continue;
            };
            let bits = self.synced.entry(conn).or_insert_with(|| vec![0; words]);
            let row = self.catchups.entry(conn).or_insert_with(|| ClientCatchUp {
                active: None,
                credit: i64::MAX,
                cursor: 0,
                candidate: None,
            });
            let active = row.active.as_ref().map(|a| a.g);
            let mut active_reached = false;
            let mut best: Option<(u32, u32)> = None;
            let mut next = reached.next();
            for &(net, g) in &self.by_net {
                while next.is_some_and(|n| n < net) {
                    next = reached.next();
                }
                let is_reached = next == Some(net);
                let gi = g as usize;
                let synced = bit(bits, gi);
                if Some(g) == active {
                    active_reached = is_reached;
                    continue;
                }
                if is_reached && !synced {
                    if !bit(&self.edited, gi) {
                        set_bit(bits, gi, true);
                    } else {
                        let d = (g + total - row.cursor % total) % total;
                        if best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, g));
                        }
                    }
                } else if !is_reached && synced {
                    set_bit(bits, gi, false);
                }
            }
            row.candidate = best.map(|(_, g)| g);
            if active.is_some() && !active_reached {
                if let Some(a) = row.active.take() {
                    self.held -= a.charged;
                }
                self.stats.catchups_abandoned += 1;
            }
        }
    }

    /// Where global region `g` is: its field and index.
    fn locate(&self, g: u32) -> Option<(u8, usize)> {
        let g = g as usize;
        self.fields
            .iter()
            .find(|(_, f)| g >= f.offset && g < f.offset + f.regions.len())
            .map(|(&id, f)| (id, g - f.offset))
    }

    /// Stage 3.1b (VOX-08e, G1): starts catch-ups, clients taking turns from [`Self::turn`], at
    /// most [`MAX_CATCHUP_STARTS_PER_FLUSH`]. A client starts one only when it has none, has a
    /// candidate, its queue is under [`CATCHUP_QUEUE_WATERMARK`] and its bucket covers page 0,
    /// so a stalled client never starts one. The region's bound is charged against
    /// [`MAX_CATCHUP_BYTES_HELD`] before anything is encoded; when the client whose turn it is
    /// does not fit, no client after it starts one this flush. The region is then encoded once,
    /// at its seq (V15); the drain closed every open batch, so the chunks hold exactly that
    /// state.
    fn start_catch_ups(&mut self, core: &ReplicationServer, fields: &VoxelNetFields, tick: u64) {
        let hz = i64::from(self.tick_rate);
        let rate = i64::from(self.catchup_kbps()) * 1024;
        for row in self.catchups.values_mut() {
            row.credit = row.credit.saturating_add(rate).min(rate * hz);
        }
        if !self
            .catchups
            .values()
            .any(|r| r.active.is_none() && r.candidate.is_some())
        {
            return;
        }
        let turn = self.turn;
        let mut started = 0;
        let mut blocked = None;
        let mut last = None;
        // Every row once, in ascending order from the turn, wrapping; with no allocation.
        let first_row = |s: &Self| s.catchups.keys().next().copied();
        let mut at = turn
            .and_then(|t| self.catchups.range(t..).next().map(|(c, _)| *c))
            .or_else(|| first_row(self));
        let mut visited = 0;
        while let Some(conn) = at {
            if visited == self.catchups.len() || started == MAX_CATCHUP_STARTS_PER_FLUSH {
                break;
            }
            visited += 1;
            at = self
                .catchups
                .range((Bound::Excluded(conn), Bound::Unbounded))
                .next()
                .map(|(c, _)| *c)
                .or_else(|| first_row(self));
            let Some(row) = self.catchups.get(&conn) else {
                continue;
            };
            let (None, Some(g)) = (&row.active, row.candidate) else {
                continue;
            };
            if core
                .queued_rpcs(conn)
                .is_none_or(|q| q >= CATCHUP_QUEUE_WATERMARK)
            {
                continue;
            }
            let Some((id, i)) = self.locate(g) else {
                continue;
            };
            let (Some(f), Some(chunks)) = (self.fields.get(&id), fields.chunks(id)) else {
                continue;
            };
            let r = &f.regions[i];
            let Ok(region) = chunks.region(r.rect) else {
                continue;
            };
            let charge = region.max_encoded_len() as u64;
            let page0 = page_message_bytes(region.max_encoded_len().min(MAX_PAGE_BYTES)) as i64;
            if row.credit < page0 * hz {
                continue;
            }
            if self.held + charge > MAX_CATCHUP_BYTES_HELD {
                blocked = Some(conn);
                break;
            }
            // Charged before anything is encoded (G1).
            self.held += charge;
            self.stats.peak_catchup_bytes = self.stats.peak_catchup_bytes.max(self.held);
            let (coord, seq) = (r.coord, r.seq);
            let bytes = match encode_chunk_edits(&region, &chunks.region_edits(&region)) {
                Ok(b) => b,
                Err(e) => {
                    self.held -= charge;
                    tracing::warn!(field = id, "a voxel catch-up was not encoded: {e}");
                    continue;
                }
            };
            let pages = bytes.len().div_ceil(MAX_PAGE_BYTES).max(1) as u16;
            if let Some(row) = self.catchups.get_mut(&conn) {
                row.cursor = g.wrapping_add(1);
                row.active = Some(CatchUp {
                    g,
                    field: id,
                    coord,
                    seq,
                    bytes,
                    pages,
                    next: 0,
                    charged: charge,
                    progress: tick,
                    started: tick,
                });
            }
            self.stats.catchups_started += 1;
            started += 1;
            last = Some(conn);
        }
        if blocked.is_some() {
            self.abandon_slow(tick);
        }
        self.turn = match (blocked, last) {
            (Some(b), _) => Some(b),
            (None, Some(l)) => self
                .catchups
                .range((Bound::Excluded(l), Bound::Unbounded))
                .next()
                .map(|(c, _)| *c),
            (None, None) => turn,
        };
    }

    /// C2 (#878 review): while a start waits on [`MAX_CATCHUP_BYTES_HELD`], every catch-up
    /// that has run longer than [`CATCHUP_STALL_SECONDS`] plus [`CATCHUP_SLOW_FACTOR`] times
    /// its pages' time at the clamped catch-up rate is abandoned and its bytes freed. The stall
    /// rule catches only a catch-up that queues nothing; this catches one that queues a page
    /// just often enough to dodge it. The waiting client keeps the turn, so it starts first.
    fn abandon_slow(&mut self, tick: u64) {
        let hz = u64::from(self.tick_rate.max(1));
        let rate = u64::from(self.catchup_kbps()).max(1) * 1024;
        for row in self.catchups.values_mut() {
            let Some(a) = &row.active else {
                continue;
            };
            let bytes = a.bytes.len() as u64 + u64::from(a.pages) * page_message_bytes(0);
            let bound =
                CATCHUP_STALL_SECONDS * hz + (CATCHUP_SLOW_FACTOR * bytes * hz).div_ceil(rate);
            if tick.saturating_sub(a.started) > bound {
                self.held -= a.charged;
                row.active = None;
                self.stats.catchups_slow += 1;
            }
        }
    }

    /// Stage 3.1c (VOX-08e, V9): each catch-up's pages in order through `send_rpc_to`, while the
    /// client's queue is under the watermark and its bucket covers the page. `RpcQueueFull`
    /// waits. The last page queued syncs the region and frees the bytes; no page for
    /// [`CATCHUP_STALL_SECONDS`] abandons it. A flush where every catch-up waits allocates
    /// nothing; a page queued allocates its bytes and replication's message.
    fn page_catch_ups(&mut self, core: &mut ReplicationServer, tick: u64) {
        let hz = i64::from(self.tick_rate);
        let stall = CATCHUP_STALL_SECONDS * u64::from(self.tick_rate);
        for (&conn, row) in self.catchups.iter_mut() {
            let Some(a) = row.active.as_mut() else {
                continue;
            };
            let mut failed = false;
            while a.next < a.pages {
                if core
                    .queued_rpcs(conn)
                    .is_none_or(|q| q >= CATCHUP_QUEUE_WATERMARK)
                {
                    break;
                }
                let from = usize::from(a.next) * MAX_PAGE_BYTES;
                let to = (from + MAX_PAGE_BYTES).min(a.bytes.len());
                let slice = a.bytes.get(from..to).unwrap_or(&[]);
                let cost = page_message_bytes(slice.len());
                if row.credit < cost as i64 * hz {
                    break;
                }
                let page = VoxelRegionPage {
                    field: a.field,
                    region_x: a.coord[0],
                    region_y: a.coord[1],
                    seq: a.seq,
                    page: a.next,
                    pages: a.pages,
                    bytes: NetPage(slice.to_vec()),
                };
                match core.send_rpc_to(conn, page) {
                    Ok(()) => {
                        a.next += 1;
                        a.progress = tick;
                        row.credit -= cost as i64 * hz;
                        self.stats.pages_sent += 1;
                        self.stats.page_bytes += cost;
                    }
                    Err(ReplicationError::RpcQueueFull) => break,
                    Err(e) => {
                        tracing::warn!(field = a.field, "a voxel catch-up was abandoned: {e}");
                        failed = true;
                        break;
                    }
                }
            }
            if a.next == a.pages {
                if let Some(bits) = self.synced.get_mut(&conn) {
                    set_bit(bits, a.g as usize, true);
                }
                self.held -= a.charged;
                row.active = None;
                self.stats.catchups_completed += 1;
            } else if failed || tick.saturating_sub(a.progress) > stall {
                self.held -= a.charged;
                row.active = None;
                if failed {
                    self.stats.catchups_abandoned += 1;
                } else {
                    self.stats.catchups_stalled += 1;
                }
            }
        }
        debug_assert_eq!(
            self.held,
            self.catchups
                .values()
                .filter_map(|r| r.active.as_ref())
                .map(|a| a.charged)
                .sum::<u64>(),
            "the held catch-up bytes are the sum of the live catch-ups"
        );
    }

    /// Stage 3.2 and 3.3: the batches, under the byte pacing.
    fn send_batches(&mut self, core: &mut ReplicationServer, tick: u64) {
        let hz = i64::from(self.tick_rate);
        // Bytes × hz: one tick's refill is the rate itself, and the credit never banks more.
        let rate = i64::from(self.edits_kbps()) * 1024;
        self.credit = (self.credit + rate).min(rate);
        self.multicast_last.clear();
        if self.regions == 0 || self.credit <= 0 {
            return;
        }
        let total = self.regions;
        let start = self.cursor % total;
        let mut last = None;
        'walk: for pass in 0..2 {
            for (&id, f) in self.fields.iter_mut() {
                for (i, r) in f.regions.iter_mut().enumerate() {
                    let g = f.offset + i;
                    if (pass == 0 && g < start) || (pass == 1 && g >= start) {
                        continue;
                    }
                    let Some(net) = r.net else {
                        continue;
                    };
                    let Some(group) = r.pending.front().map(|p| p.tick) else {
                        continue;
                    };
                    if self.credit <= 0 {
                        break 'walk;
                    }
                    while let Some(p) = r.pending.front().filter(|p| p.tick == group) {
                        let rpc = VoxelEditBatch {
                            field: id,
                            region_x: r.coord[0],
                            region_y: r.coord[1],
                            seq: p.seq,
                            edits: NetEdits(p.edits.clone()),
                        };
                        match core.multicast(net, rpc) {
                            Ok(()) => {
                                if self.multicast_last.last() != Some(&(g as u32)) {
                                    self.multicast_last.push(g as u32);
                                }
                                self.credit -= p.bytes as i64 * hz;
                                self.stats.batches_sent += 1;
                                self.stats.batch_bytes += p.bytes;
                            }
                            Err(ReplicationError::RpcQueueFull) => {
                                self.stats.groups_waited += 1;
                                last = Some(g.wrapping_sub(1));
                                break 'walk;
                            }
                            Err(e) => {
                                self.stats.batches_dropped += 1;
                                tracing::warn!(
                                    field = id,
                                    seq = p.seq,
                                    "a voxel edit batch was dropped: {e}"
                                );
                            }
                        }
                        let Some(p) = r.pending.pop_front() else {
                            break;
                        };
                        f.backlog = f.backlog.saturating_sub(p.bytes);
                        for (c, b) in &p.charges {
                            if let Some(held) = self.conn_backlog.get_mut(c) {
                                *held = held.saturating_sub(*b);
                            }
                        }
                    }
                    last = Some(g);
                }
            }
        }
        if let Some(g) = last {
            self.cursor = g.wrapping_add(1) % total;
        }
        let _ = tick;
    }
}

/// Adds the server to an app: [`VoxelNetServer::install`] on the
/// plugin's world, with every field already in its [`VoxelNetFields`], and the flush as a
/// `NetSend` callback at [`FLUSH_ORDER`], before replication's send. The game runs the world's
/// schedule in `Tick`, as replication expects. `plugin` must be a server's.
pub fn add_voxel_server(
    app: &mut App,
    plugin: &ReplicationPlugin,
    desc: VoxelNetDesc,
    params: VoxelNetParams,
) -> Result<(), VoxelNetError> {
    let core = plugin
        .server()
        .ok_or_else(|| VoxelNetError::Region("the replication plugin is not a server's".into()))?;
    let world = Arc::clone(plugin.host().world());
    let tick_rate = u16::try_from(app.clock().tick_rate()).unwrap_or(u16::MAX);
    // Region state in replay keyframes (REPL-41), before anything records.
    core.lock()
        .map_err(|_| VoxelNetError::Region("the server lock is poisoned".into()))?
        .add_keyframe_source(
            crate::keyframe::VOXEL_KEYFRAME_SOURCE,
            crate::keyframe::write_regions,
        )
        .map_err(|e| VoxelNetError::Region(format!("the voxel replay source: {e}")))?;
    {
        let mut w = world
            .lock()
            .map_err(|_| VoxelNetError::Region("the world's lock is poisoned".into()))?;
        VoxelNetServer::install(
            &mut w,
            plugin.host().registry(),
            desc,
            params,
            u32::from(plugin.config.budget_kbps_avg),
            tick_rate,
        )?;
    }
    app.frame_loop_mut().add_phase_callback(
        FramePhase::NetSend,
        FLUSH_ORDER,
        FLUSH_CALLBACK,
        move |ctx| {
            let Ok(mut core) = core.lock() else {
                return tracing::warn!("voxel flush skipped: the server lock is poisoned");
            };
            let Ok(mut world) = world.lock() else {
                return tracing::warn!("voxel flush skipped: the world lock is poisoned");
            };
            if let Some(s) = world.resource_mut::<VoxelNetServer>() {
                s.set_tick_rate(u16::try_from(ctx.clock.tick_rate()).unwrap_or(u16::MAX));
            }
            flush_voxel_server(&mut core, &mut world, ctx.tick.0);
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_refills_by_tick_and_holds_its_burst() {
        let mut b = PixelBucket::full(0, 600, 60, 2);
        assert_eq!(b.refill(0, 600, 60, 2), 1200);
        b.take(1200, 60);
        assert_eq!(b.refill(0, 600, 60, 2), 0);
        assert_eq!(b.refill(1, 600, 60, 2), 10);
        assert_eq!(b.refill(60, 600, 60, 2), 600);
        assert_eq!(b.refill(10_000, 600, 60, 2), 1200, "capped at the burst");
        assert_eq!(
            b.refill(5, 600, 60, 2),
            1200,
            "an older tick refills nothing"
        );
    }

    #[test]
    fn a_batch_message_is_its_list_plus_26_bytes() {
        assert_eq!(BATCH_BASE_BYTES, 36);
        assert_eq!(batch_message_bytes(10 + 22), 58);
        assert_eq!(batch_message_bytes(MAX_EDIT_BYTES), 986);
    }

    #[test]
    fn bits_set_and_clear() {
        let mut bits = vec![0u64; 2];
        set_bit(&mut bits, 70, true);
        assert!(bit(&bits, 70) && !bit(&bits, 69));
        set_bit(&mut bits, 70, false);
        assert!(!bit(&bits, 70));
        assert!(!bit(&bits, 1000));
    }
}
