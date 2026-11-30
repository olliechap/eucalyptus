//! Version 1 of the voxel wire: four RPCs and two components, all on replication's reliable,
//! ordered `events` channel, so they arrive in send order.
//!
//! **What VOX-08d and VOX-08e each do with them.** Every field is defined here once, and VOX-08e
//! changes no type, no hash and no meaning (R5):
//! - [`VoxelEditRequest`] and [`VoxelEditBatch`] are the live edit stream, built in VOX-08d.
//! - [`VoxelRegionPage`] and [`VoxelResync`] are the catch-up, built in VOX-08e. The server's
//!   validator refuses a resync only for an unknown field or region (the stable reasons are set
//!   from the first build); the server honours or ignores the rest, and a client assembles one
//!   catch-up at a time.
//!
//! An end built with VOX-08d and one built with VOX-08e share a Hello and interoperate safely:
//! a VOX-08d client drops pages and leaves edited regions `Unsynced`; a VOX-08e client against
//! a VOX-08d server never gets a page and leaves edited regions `Unsynced`.

use euc_ecs::Component;
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::{BitError, BitReader, BitWriter, NetCodec};
use euc_voxel_data::{decode_edits, encode_edits, VoxelEdit};

use crate::{MAX_EDIT_BYTES, MAX_PAGE_BYTES};

/// The bits of a list's or a page's length.
const LEN_BITS: u32 = 10;

/// An edit list on the wire: a 10-bit length, at most [`MAX_EDIT_BYTES`], then the list's `MVED`
/// bytes ([`encode_edits`]). Encoding refuses a list over the cap; decoding refuses a longer
/// length and any bytes [`decode_edits`] refuses, which makes the RPC `Malformed`. Reflected as
/// a `Vec<VoxelEdit>`, so the replay privacy check walks it.
#[derive(Clone, Debug, Default, PartialEq, Reflect)]
pub struct NetEdits(pub Vec<VoxelEdit>);

/// One catch-up page's bytes: a 10-bit length, at most [`MAX_PAGE_BYTES`], then the bytes
/// (VOX-08e).
#[derive(Clone, Debug, Default, PartialEq, Reflect)]
pub struct NetPage(pub Vec<u8>);

// Edits and bytes: no entity reference (REPL-38).
euc_transport::no_entity_refs!(NetEdits, NetPage);

fn write_bytes(w: &mut BitWriter<'_>, bytes: &[u8], cap: usize) -> Result<(), BitError> {
    if bytes.len() > cap {
        return Err(BitError::OutOfRange);
    }
    w.write_bits(bytes.len() as u64, LEN_BITS)?;
    for &b in bytes {
        w.write_bits(u64::from(b), 8)?;
    }
    Ok(())
}

/// Reads a length and that many bytes, refusing a length past `cap` before reserving anything.
fn read_bytes(r: &mut BitReader<'_>, cap: usize) -> Result<Vec<u8>, BitError> {
    let len = r.read_bits(LEN_BITS)? as usize;
    if len > cap {
        return Err(BitError::OutOfRange);
    }
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        out.push(r.read_bits(8)? as u8);
    }
    Ok(out)
}

impl NetCodec for NetEdits {
    const MAX_BITS: u32 = LEN_BITS + 8 * MAX_EDIT_BYTES as u32;

    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        write_bytes(w, &encode_edits(&self.0), MAX_EDIT_BYTES)
    }

    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let bytes = read_bytes(r, MAX_EDIT_BYTES)?;
        decode_edits(&bytes)
            .map(Self)
            .map_err(|_| BitError::OutOfRange)
    }
}

impl NetCodec for NetPage {
    const MAX_BITS: u32 = LEN_BITS + 8 * MAX_PAGE_BYTES as u32;

    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        write_bytes(w, &self.0, MAX_PAGE_BYTES)
    }

    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        read_bytes(r, MAX_PAGE_BYTES).map(Self)
    }
}

/// A client asks the server to apply `edits` to field `field`. To the server, reliable, at most
/// [`crate::REQUEST_PER_SECOND`] a second. The validator checks it in the module spec's order;
/// the drain then refuses it as `"busy"` or `"budget"`, or applies it whole.
#[euc_replication::rpc(to_server, reliable, max_per_second = 8)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct VoxelEditRequest {
    pub field: u8,
    pub edits: NetEdits,
}

/// The accepted edits that touch region (`region_x`, `region_y`) of field `field`, in the order
/// the server applied them: the region's batch `seq`. Multicast about the region's entity,
/// reliable. A region's seqs start at 1 and go up by one for each batch, never wrapping; a
/// client applies a batch only at its last seq plus one, each edit with
/// `VoxelChunks::apply_within` over the region's rect, and compares seqs only within one field
/// and region.
#[euc_replication::rpc(multicast, reliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct VoxelEditBatch {
    pub field: u8,
    pub region_x: u16,
    pub region_y: u16,
    pub seq: u32,
    pub edits: NetEdits,
}

/// One page of a region's catch-up (VOX-08e), to one client, reliable.
/// - `seq` is the region's seq `S` when the catch-up was encoded: the last batch it holds.
/// - `page` counts from 0 and `pages` is the total; `pages` is the same on every page of one
///   `seq`, and the server never interleaves two catch-ups to one client.
/// - `bytes` is the page's slice of one `MVCE` encoding of the region (`encode_chunk_edits`), in
///   page order. The pages' bytes joined, decoded against the region, are its absolute state at
///   `S`; the client loads them with `load_region_edits` and applies batches after `S`.
/// - After an abandon (the region left the client's reach, or the catch-up stalled), a catch-up
///   may restart from page 0 at the same `seq`; the client takes page 0 as a fresh start.
#[euc_replication::rpc(to_client, reliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct VoxelRegionPage {
    pub field: u8,
    pub region_x: u16,
    pub region_y: u16,
    pub seq: u32,
    pub page: u16,
    pub pages: u16,
    pub bytes: NetPage,
}

/// A client asks for a fresh catch-up of a region (VOX-08e): to the server, reliable, at most
/// [`crate::RESYNC_PER_SECOND`] a second. `have` is the client's last applied seq for the region,
/// 0 for none. The server may ignore it; it is never a refusal of anything. The validator
/// refuses only a field or region coordinate the server does not have ("voxel: unknown field",
/// "voxel: unknown region"); the server honours the rest only for a region synced for the sender
/// and not its catch-up in flight, and ignores and counts every other.
#[euc_replication::rpc(to_server, reliable, max_per_second = 2)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct VoxelResync {
    pub field: u8,
    pub region_x: u16,
    pub region_y: u16,
    pub have: u32,
}

/// On each region entity, on the reliable event stream, so a client has it with the spawn.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = event, condition = All)]
pub struct NetVoxelRegion {
    pub field: u8,
    pub region_x: u16,
    pub region_y: u16,
    /// The region's pixels: x, y, width, height.
    pub rect_x: u32,
    pub rect_y: u32,
    pub rect_w: u32,
    pub rect_h: u32,
    /// The region's fixed FNV-1a-64 base hash (`region_base_hash`), as an `i64` bit pattern
    /// (reflection has no `u64`).
    pub base_hash: i64,
    /// True once a batch has closed for the region. Set after the sync pass of the send that
    /// carries it, so a client that sees it `false` on a spawn sent on `events` has missed no
    /// batch. A REPL-10 join batch is encoded before its ack, so its `false` can be stale: an edit
    /// that closes in flight leaves that client `Synced` at the base for a moment, and the
    /// server's catch-up, whose page is above the client's seq, brings it to the server's state
    /// (reviews/p4m-b16d-pr864-review.md C4, VOX-08e).
    pub edited: bool,
}

impl Component for NetVoxelRegion {}

/// On a field's descriptor entity (global class), on the reliable event stream (V16, R4).
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = event, condition = All)]
pub struct NetVoxelField {
    pub field: u8,
    pub width: u32,
    pub height: u32,
    pub chunk_size: u16,
    pub region_chunks: u8,
    pub texels: bool,
    /// The server's caps, so an honest client never trips one. A client clamps them to its own
    /// constants.
    pub max_edits_per_request: u8,
    pub max_edit_area: u32,
    pub pixels_per_s: u32,
    /// The fold (`field_fold`, R4): FNV-1a-64 over `width`, `height`, `chunk_size`,
    /// `region_chunks`, `texels` and then each region's base hash, as an `i64` bit pattern.
    pub base_hash: i64,
}

impl Component for NetVoxelField {}
