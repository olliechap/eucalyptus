//! Stage 1, the validator (V5): the checks a request passes in the server's replication receive,
//! in the module spec's order, and the same checks a client runs before it sends.

use euc_ecs::World;
use euc_transport::ConnectionId;
use euc_voxel_data::{EditOp, EditShape, VoxelEdit};

use crate::desc::FieldGeometry;
use crate::reasons::{EDIT_COUNT, NO_TEXELS, OUTSIDE, TOO_LARGE, UNKNOWN_FIELD};
#[cfg(feature = "unfinished-sync")]
use crate::reasons::{NOT_RELEVANT, UNKNOWN_REGION};
use crate::{VoxelEditPolicy, VoxelEditRequest, VoxelResync, SLICE_COST_PIXELS};

/// The caps a request is checked against: the server's settings, or on a client the
/// descriptor's, clamped to the client's own constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditCaps {
    pub max_edits_per_request: u32,
    pub max_edit_area: u32,
}

/// The bytes `edit` takes in an `MVED` list: 9, 17 or 13 for a pixel, rect or disc, plus 4, 3,
/// 5 or 5 for a set, raise, paint or blend. At most [`crate::MAX_ONE_EDIT_BYTES`].
pub fn edit_len(edit: &VoxelEdit) -> usize {
    let shape = match edit.shape {
        EditShape::Pixel { .. } => 1 + 8,
        EditShape::Rect { .. } => 1 + 16,
        EditShape::Disc { .. } => 1 + 12,
    };
    let op = match edit.op {
        EditOp::Set(_) => 1 + 3,
        EditOp::Raise(_) => 1 + 2,
        EditOp::Paint(_) | EditOp::Blend(_) => 1 + 4,
    };
    shape + op
}

/// A request's cost against the sender's pixel bucket: each edit's clipped area plus
/// [`SLICE_COST_PIXELS`] for each region it touches (V8). Edits that miss the field cost
/// nothing (the validator refuses them first).
pub fn request_cost(geom: &FieldGeometry, edits: &[VoxelEdit]) -> u64 {
    edits
        .iter()
        .filter_map(|e| geom.clip(e))
        .map(|b| area(b) + SLICE_COST_PIXELS * geom.regions_of(b).count() as u64)
        .sum()
}

fn area([x0, y0, x1, y1]: [u32; 4]) -> u64 {
    u64::from(x1 - x0) * u64::from(y1 - y0)
}

/// Stage 1's checks 2 to 5, in order, for a request to a field of `geom`: the count (1 to
/// `max_edits_per_request`), every edit inside the field, every clipped box's area (at most
/// `max_edit_area`) and side (at most a region's), the areas' sum (at most four times
/// `max_edit_area`), and no texel op on a field without texels. Gives the stable reason of the
/// first that fails.
pub fn check_edits(
    geom: &FieldGeometry,
    caps: &EditCaps,
    edits: &[VoxelEdit],
) -> Result<(), &'static str> {
    if edits.is_empty() || edits.len() as u64 > u64::from(caps.max_edits_per_request) {
        return Err(EDIT_COUNT);
    }
    if edits.iter().any(|e| geom.clip(e).is_none()) {
        return Err(OUTSIDE);
    }
    let mut sum = 0u64;
    for b in edits.iter().filter_map(|e| geom.clip(e)) {
        let [x0, y0, x1, y1] = b;
        if area(b) > u64::from(caps.max_edit_area) || x1 - x0 > geom.side || y1 - y0 > geom.side {
            return Err(TOO_LARGE);
        }
        sum += area(b);
    }
    if sum > 4 * u64::from(caps.max_edit_area) {
        return Err(TOO_LARGE);
    }
    if !geom.texels && edits.iter().any(VoxelEdit::touches_texels) {
        return Err(NO_TEXELS);
    }
    Ok(())
}

/// The validator of a [`VoxelEditRequest`], against the server's state as the previous tick
/// left it: the field (1), checks 2 to 5 ([`check_edits`]), every region touched synced for the
/// sender (6), then the game's policy on each clipped box (7). Without `unfinished-sync` there
/// is no server, so every request names an unknown field.
pub(crate) fn validate_request(
    policy: &dyn VoxelEditPolicy,
    from: ConnectionId,
    rpc: &VoxelEditRequest,
    world: &World,
) -> Result<(), &'static str> {
    #[cfg(feature = "unfinished-sync")]
    {
        let server = world
            .resource::<crate::server::VoxelNetServer>()
            .ok_or(UNKNOWN_FIELD)?;
        let (geom, caps) = server.check_view(rpc.field).ok_or(UNKNOWN_FIELD)?;
        let edits = &rpc.edits.0;
        check_edits(geom, &caps, edits)?;
        for e in edits {
            let clipped = geom.clip(e).ok_or(OUTSIDE)?;
            if geom
                .regions_of(clipped)
                .any(|[rx, ry]| !server.is_synced(from, rpc.field, [rx, ry]))
            {
                return Err(NOT_RELEVANT);
            }
        }
        for e in edits {
            let clipped = geom.clip(e).ok_or(OUTSIDE)?;
            policy.check(from, rpc.field, e, clipped, world)?;
        }
        Ok(())
    }
    #[cfg(not(feature = "unfinished-sync"))]
    {
        let _ = (policy, from, rpc, world);
        Err(UNKNOWN_FIELD)
    }
}

/// The validator of a [`VoxelResync`]: the field and the region coordinate must be the
/// server's. VOX-08d's handler then only counts it.
pub(crate) fn validate_resync(
    from: ConnectionId,
    rpc: &VoxelResync,
    world: &World,
) -> Result<(), &'static str> {
    let _ = from;
    #[cfg(feature = "unfinished-sync")]
    {
        let server = world
            .resource::<crate::server::VoxelNetServer>()
            .ok_or(UNKNOWN_FIELD)?;
        let (geom, _) = server.check_view(rpc.field).ok_or(UNKNOWN_FIELD)?;
        geom.index(rpc.region_x, rpc.region_y)
            .map(drop)
            .ok_or(UNKNOWN_REGION)
    }
    #[cfg(not(feature = "unfinished-sync"))]
    {
        let _ = (rpc, world);
        Err(UNKNOWN_FIELD)
    }
}
