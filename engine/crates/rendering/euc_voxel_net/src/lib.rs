//! `euc_voxel_net`: replicated voxel edits (VOX-08d) and their catch-up (VOX-08e).
//!
//! Several players edit one voxel height field and see the same result. A client asks the
//! server for a list of [`VoxelEdit`]s ([`VoxelEditRequest`]). The server checks it (the
//! validator, in the order the module spec lists, then the drain's `"busy"` and `"budget"`),
//! applies it to its own chunks and multicasts the accepted edits as [`VoxelEditBatch`]es, one
//! ordered stream per region, to every client the region reaches. Each client applies each
//! region's slice of each edit with [`VoxelChunks::apply_within`], so every end holds the same
//! heights, chunk bytes and texels.
//!
//! A field is cut into square regions of [`VoxelNetDesc::region_chunks`] chunks a side. Each
//! region is one replicated entity of class [`REGION_CLASS`] with a [`NetVoxelRegion`], and each
//! field has one descriptor entity of the global class [`FIELD_CLASS`] with a
//! [`NetVoxelField`]. A client checks the descriptor against its own copy of the field (the same
//! base) before it follows any region, and refuses a field that differs loudly
//! ([`VoxelNetError::Mismatch`]).
//!
//! The voxel bytes on every link are paced as a share of replication's byte budget
//! (`voxel.net_edits_kbps`), and every server-side cap is a named constant here or a setting in
//! [`VoxelNetParams`].
//!
//! A client that has not seen a region's batches from its first (a late joiner, a region
//! re-entered after an edit, a dropped multicast, a gap) gets a catch-up: the server encodes the
//! region's edits once at its seq `S` and pages them ([`VoxelRegionPage`]) at
//! `voxel.net_catchup_kbps`, under a cap on the bytes it holds over every client
//! ([`MAX_CATCHUP_BYTES_HELD`]). The client assembles one catch-up at a time, loads it as the
//! region's absolute state at `S`, and applies the batches after `S`. A client that finds a gap
//! or refuses a catch-up asks again with a [`VoxelResync`], at most [`RESYNC_PER_SECOND`] a
//! second.
//!
//! Depends on `euc_voxel_data` and replication, never on `euc_voxel` or the renderer, so a
//! dedicated server links it.

#![forbid(unsafe_code)]

mod desc;
mod params;
mod stats;
mod validate;
pub mod wire;

mod follow;
mod keyframe;
mod server;

use std::sync::Arc;

use euc_ecs::World;
use euc_replication::{
    NetClassDesc, RegistryError, ReplicationError, ReplicationRegistryBuilder, RpcRejectReason,
};
use euc_transport::ConnectionId;

pub use desc::{field_fold, FieldGeometry, VoxelNetField, VoxelNetFields};
pub use params::{
    VoxelNetParams, NET_CATCHUP_KBPS, NET_EDITS_KBPS, NET_MAX_EDITS_PER_REQUEST, NET_MAX_EDIT_AREA,
    NET_PIXELS_PER_S,
};
pub use stats::{VoxelFollowStats, VoxelNetStats};
pub use validate::{check_edits, edit_len, request_cost, EditCaps};
pub use wire::v1::{
    NetEdits, NetPage, NetVoxelField, NetVoxelRegion, VoxelEditBatch, VoxelEditRequest,
    VoxelRegionPage, VoxelResync,
};

pub use follow::{
    add_voxel_follow, follow_arrivals, follow_state, install_voxel_follow, request_edits,
    send_voxel_resyncs, VoxelFollow, VoxelFollowState, VoxelFollowSystem, FOLLOW_SYSTEM,
    RESYNC_CALLBACK, RESYNC_ORDER,
};
pub use keyframe::{
    add_voxel_keyframe_sink, add_voxel_keyframe_source, ReplayRegionSeed, VOXEL_KEYFRAME_SOURCE,
};
pub use server::{
    add_voxel_server, apply_requests, flush_voxel_server, server_arrivals, VoxelNetServer,
    APPLY_REQUESTS_SYSTEM, FLUSH_CALLBACK, FLUSH_ORDER,
};

pub use euc_voxel_data::{VoxelChunks, VoxelEdit};

/// Entry points for the keyframe sink's allocation test and fuzzing (VOX-16). Not an API.
#[doc(hidden)]
pub mod fuzz {
    pub use crate::keyframe::MAX_SEED_HELD;

    /// One keyframe record into the sink, as a seek's keyframe hands it: what
    /// [`crate::add_voxel_keyframe_sink`] installs.
    pub fn keyframe_record(
        world: &mut euc_ecs::World,
        tick: u64,
        record: &[u8],
    ) -> Result<(), String> {
        crate::keyframe::read_regions(world, tick, record)
    }
}

/// The replication class of a field's region entities, whose radius is
/// [`VoxelNetDesc::region_radius_m`].
pub const REGION_CLASS: &str = "voxel_region";
/// The replication class of a field's descriptor entity: global, so every client has it.
pub const FIELD_CLASS: &str = "voxel_field";

/// One `MVED` list's bytes at most: its header (10) and 43 of the largest edit (22), under
/// replication's `MAX_RPC_BYTES` (1,024) with a request's or a batch's other fields.
pub const MAX_EDIT_BYTES: usize = 960;
/// The bytes of an `MVED` list's header: magic, version and count.
pub const EDITS_HEADER_BYTES: usize = 10;
/// The bytes of the largest edit: a rect (17) and a paint or blend (5).
pub const MAX_ONE_EDIT_BYTES: usize = 22;
/// The most edits one request carries: `(MAX_EDIT_BYTES - 10) / 22`, the top of
/// `voxel.net_max_edits_per_request`.
pub const MAX_EDITS_PER_REQUEST: u32 =
    ((MAX_EDIT_BYTES - EDITS_HEADER_BYTES) / MAX_ONE_EDIT_BYTES) as u32;
/// One catch-up page's bytes at most (VOX-08e): with the page's fixed fields (114 bits) it is
/// under `MAX_RPC_BYTES`.
pub const MAX_PAGE_BYTES: usize = 960;
/// A region's pixel area at most. Registering a field refuses one whose region,
/// `(region_chunks × chunk_size)²` pixels, is above it, so a region is at most 256 pixels a
/// side and a catch-up at most about 800 KB (the PR #859 review's M2).
pub const MAX_REGION_PIXELS: u32 = 65_536;
/// The most region chunks a side: `32 × 8`, the smallest chunk size, is 256 pixels.
pub const MAX_REGION_CHUNKS: u8 = 32;
/// The most regions one edit reaches. An edit's clipped box is at most one region side on each
/// axis (the validator's side check), so it touches at most 2 × 2 regions (V8).
pub const MAX_EDIT_REGIONS: usize = 4;
/// The pixels a request is charged for each region slice of each edit, on top of its area (V8).
pub const SLICE_COST_PIXELS: u64 = 256;
/// The closed, unsent batch bytes one field may hold; past it a request is `"busy"` (V10).
pub const MAX_PENDING_EDIT_BYTES: u64 = 65_536;
/// One sender's share of [`MAX_PENDING_EDIT_BYTES`], so one client cannot turn every honest edit
/// into `"busy"` (R3).
pub const MAX_PENDING_EDIT_BYTES_PER_CONNECTION: u64 = MAX_PENDING_EDIT_BYTES / 4;
/// The batches one region may close in one tick; past it a request is `"busy"` (V14).
pub const MAX_TICK_BATCHES: u16 = 16;
/// The batch message bytes a client buffers for the one region it is assembling, at most
/// (VOX-08e, the plan ruling's G4). A catch-up of `B` bytes at the catch-up rate `c` overlaps at
/// most `B × e / c` of batches at the edit rate `e`, plus one tick group: about 212 KB for a
/// fully edited default region at the defaults, and 4 MiB covers `e / c` up to 5 at
/// [`MAX_REGION_PIXELS`]. A client cannot know the server's clamped rates without a wire change,
/// so the bound is this constant. Past it the buffer is cleared, the assembly finishes and the
/// region resyncs at the run's end.
pub const MAX_ASSEMBLY_BUFFER_BYTES: u64 = 4 << 20;
/// Catch-up pages are queued only while `queued_rpcs` is below it (VOX-08e, V9).
pub const CATCHUP_QUEUE_WATERMARK: usize = 16;
/// The catch-up bytes the server holds over every client, at most (VOX-08e, G1): about 21
/// catch-ups of a region at [`MAX_REGION_PIXELS`], 85 at the default region. A memory-safety
/// bound, so a constant and not a setting. A catch-up is charged its region's
/// `ChunkRegion::max_encoded_len` before it is encoded; one that does not fit waits.
pub const MAX_CATCHUP_BYTES_HELD: u64 = 16 << 20;
/// Catch-ups the server starts in one flush, at most (G1), so a reconnect wave does not encode
/// every region in one send.
pub const MAX_CATCHUP_STARTS_PER_FLUSH: usize = 4;
/// A catch-up that queues no page for this long is abandoned and its bytes freed (G1), so a
/// stalled client cannot hold the shared cap.
pub const CATCHUP_STALL_SECONDS: u64 = 5;
/// While a catch-up start waits on [`MAX_CATCHUP_BYTES_HELD`], a catch-up that has run longer
/// than [`CATCHUP_STALL_SECONDS`] plus this many times its pages' time at the catch-up rate is
/// abandoned and its bytes freed (#878 review C2), so a client that reads just fast enough to
/// dodge the stall rule cannot hold the cap. An honest client at a quarter of the rate still
/// finishes, and a server whose starts never wait abandons nothing.
pub const CATCHUP_SLOW_FACTOR: u64 = 4;
/// A region still `Unsynced` with no assembly this long after its [`VoxelResync`] was sent asks
/// again (#878 review C3): replication may have refused the resync as `RateLimited`, and nothing
/// else would. At most one resync a region every this many seconds, inside
/// [`RESYNC_PER_SECOND`]; extra resyncs while the server is catching the region up are ignored
/// there, so an honoured one ends in a catch-up and the retries stop.
pub const RESYNC_RETRY_SECONDS: u64 = 3;
/// The bits of a [`VoxelRegionPage`] before its bytes: field (8), region (16 + 16), seq (32),
/// page (16), pages (16) and the bytes' length (10).
pub const PAGE_FIXED_BITS: u64 = 8 + 16 + 16 + 32 + 16 + 16 + 10;
/// [`VoxelEditRequest`]s a client may send a second, in its `#[rpc]` attribute and so in the
/// schema hash.
pub const REQUEST_PER_SECOND: u16 = 8;
/// [`VoxelResync`]s a client may send a second, in its `#[rpc]` attribute.
pub const RESYNC_PER_SECOND: u16 = 2;
/// The pixel bucket's burst on the server, in seconds of `voxel.net_pixels_per_s`; a client's
/// own bucket holds one second, as replication's RPC buckets split (V19).
pub const SERVER_PIXEL_BURST_SECONDS: u64 = 2;

/// The bits of a multicast RPC's header: kind (8), tick (64), id (16) and the entity it is
/// about (32), as replication's `wire::rpc` writes them.
pub const MULTICAST_HEADER_BITS: u64 = 8 + 64 + 16 + 32;
/// The bits of a [`VoxelEditBatch`] before its list's bytes: field (8), region (16 + 16), seq
/// (32) and the list's length (10).
pub const BATCH_FIXED_BITS: u64 = 8 + 16 + 16 + 32 + 10;

/// The bytes a catch-up page's message is charged for `len` bytes of `MVCE`, header included
/// (a multicast's header, which is at least a `ToClient` RPC's).
pub const fn page_message_bytes(len: usize) -> u64 {
    (MULTICAST_HEADER_BITS + PAGE_FIXED_BITS + 8 * len as u64).div_ceil(8)
}

/// The bytes of a batch's message on the wire, header included, for an `MVED` list of
/// `mved_bytes`: what the pacing charges and what each peer receives.
pub const fn batch_message_bytes(mved_bytes: usize) -> u64 {
    (MULTICAST_HEADER_BITS + BATCH_FIXED_BITS + 8 * mved_bytes as u64).div_ceil(8)
}

/// The stable reasons a [`VoxelEditRequest`] or a [`VoxelResync`] is refused with
/// ([`RpcRejectReason::Invalid`]), in the validator's order, and the drain's two.
pub mod reasons {
    /// The field id names no registered field.
    pub const UNKNOWN_FIELD: &str = "voxel: unknown field";
    /// No edit, or more than `voxel.net_max_edits_per_request`.
    pub const EDIT_COUNT: &str = "voxel: edit count";
    /// An edit misses the field.
    pub const OUTSIDE: &str = "voxel: outside the field";
    /// An edit's clipped box is over `voxel.net_max_edit_area` or wider or taller than a region,
    /// or the request's areas sum to more than four times it.
    pub const TOO_LARGE: &str = "voxel: edit too large";
    /// A texel op on a field without texels.
    pub const NO_TEXELS: &str = "voxel: no texels";
    /// A region an edit touches is not synced for the sender.
    pub const NOT_RELEVANT: &str = "voxel: region not relevant";
    /// A [`crate::VoxelResync`] names a region the field does not have.
    pub const UNKNOWN_REGION: &str = "voxel: unknown region";
    /// The drain refused a request because the backlog, the sender's share of it, a region's
    /// batches this tick or its seq would pass their cap. Counted, never sent to anti-cheat.
    pub const BUSY: &str = "busy";
    /// The drain refused a request past the sender's pixel budget. Counted, never sent to
    /// anti-cheat.
    pub const BUDGET: &str = "budget";
}

/// How a game's fields are cut into regions, the same on both ends. Both values are protocol:
/// the radius is in the class table hash, and `region_chunks` defines what a region coordinate
/// and a seq mean, so neither is a setting (V17).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoxelNetDesc {
    /// Chunks a side of each region, 1 to [`MAX_REGION_CHUNKS`]; 4 by default.
    pub region_chunks: u8,
    /// The [`REGION_CLASS`] relevancy radius in metres, at least a region's half-diagonal.
    pub region_radius_m: f32,
}

impl VoxelNetDesc {
    /// Regions of 4 chunks a side, relevant within `region_radius_m`.
    pub fn new(region_radius_m: f32) -> Self {
        Self {
            region_chunks: 4,
            region_radius_m,
        }
    }
}

/// The game's own check of an edit a client asks for: the last stage of the validator, given
/// the edit's box clipped to the field (x0, y0, x1, y1, ends exclusive).
///
/// It runs in the server's replication receive with the world as the previous tick left it,
/// the validator's contract: **it must not panic** (a panic poisons the world's lock in
/// `NetReceive`, which stops the server). Refuse with a reason instead; the reason is what
/// anti-cheat sees as `RPC_INVALID`. An honest client can be refused here only on a race.
pub trait VoxelEditPolicy: Send + Sync + 'static {
    fn check(
        &self,
        from: ConnectionId,
        field: u8,
        edit: &VoxelEdit,
        clipped: [u32; 4],
        world: &World,
    ) -> Result<(), &'static str>;
}

/// A policy that allows every edit the engine's own checks pass.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllowAll;

impl VoxelEditPolicy for AllowAll {
    fn check(
        &self,
        _: ConnectionId,
        _: u8,
        _: &VoxelEdit,
        _: [u32; 4],
        _: &World,
    ) -> Result<(), &'static str> {
        Ok(())
    }
}

/// What can go wrong in replicated voxel edits.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VoxelNetError {
    #[error("voxel field {0} is not registered")]
    UnknownField(u8),
    /// A field or region description that registration refuses.
    #[error("voxel regions: {0}")]
    Region(String),
    /// The server's field is not this client's: another base, size, chunk size, region side or
    /// texels. The client never follows it.
    #[error("voxel field {field} differs from the server's: {what}")]
    Mismatch { field: u8, what: &'static str },
    /// A region the request touches is not synced on this client.
    #[error("a region the edits touch is not synced")]
    NotSynced,
    /// The request can never be sent: its bytes are over [`MAX_EDIT_BYTES`], or its cost is over
    /// the client's whole pixel bucket. Retrying it does not help.
    #[error("the edits are too large to send")]
    TooLarge,
    /// The client's pixel bucket is short now; it refills by the tick.
    #[error("the pixel budget is spent for now")]
    Budget,
    /// The client's own check of the request, with the validator's stable reason.
    #[error("refused: {0}")]
    Refused(&'static str),
    #[error(transparent)]
    Replication(#[from] ReplicationError),
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error(transparent)]
    Voxel(#[from] euc_voxel_data::VoxelError),
}

/// Registers the four RPCs, both components and both classes. Both ends call it with the same
/// `desc`, so their Hello hashes agree; the server calls `policy` (on a client it is unused).
/// Refuses `region_chunks` of 0 or above [`MAX_REGION_CHUNKS`] and a radius that is not a
/// positive number.
pub fn register_voxel_replication(
    b: &mut ReplicationRegistryBuilder,
    desc: &VoxelNetDesc,
    policy: impl VoxelEditPolicy,
) -> Result<(), VoxelNetError> {
    if desc.region_chunks == 0 || desc.region_chunks > MAX_REGION_CHUNKS {
        return Err(VoxelNetError::Region(format!(
            "a region is 1 to {MAX_REGION_CHUNKS} chunks a side, not {}",
            desc.region_chunks
        )));
    }
    if !(desc.region_radius_m.is_finite() && desc.region_radius_m > 0.0) {
        return Err(VoxelNetError::Region(format!(
            "the region radius {} m is not a positive number",
            desc.region_radius_m
        )));
    }
    let policy: Arc<dyn VoxelEditPolicy> = Arc::new(policy);
    b.register::<NetVoxelRegion>()?;
    b.register::<NetVoxelField>()?;
    b.register_class(NetClassDesc::new(REGION_CLASS, desc.region_radius_m))?;
    // A global class is relevant everywhere; its radius is unused but must be above 0.
    b.register_class(NetClassDesc::new(FIELD_CLASS, 1.0).with_global(true))?;
    b.register_rpc_validated::<VoxelEditRequest>(
        move |from: ConnectionId,
              rpc: &VoxelEditRequest,
              world: &World|
              -> Result<(), RpcRejectReason> {
            validate::validate_request(&*policy, from, rpc, world).map_err(RpcRejectReason::Invalid)
        },
    )?;
    b.register_rpc::<VoxelEditBatch>()?;
    b.register_rpc::<VoxelRegionPage>()?;
    b.register_rpc_validated::<VoxelResync>(
        |from: ConnectionId, rpc: &VoxelResync, world: &World| -> Result<(), RpcRejectReason> {
            validate::validate_resync(from, rpc, world).map_err(RpcRejectReason::Invalid)
        },
    )?;
    Ok(())
}
