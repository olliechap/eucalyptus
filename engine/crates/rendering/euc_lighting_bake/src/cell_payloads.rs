//! A cell bake's results as cell payloads (LGT-37): what a world cook lists in its manifest
//! beside the cell's other payloads, so the run time streams baked lighting with the cell.
//!
//! Per baked cell, one `baked_lighting` index ([`BakedCellLighting`]) and one
//! `baked_lighting_key` payload a time key ([`BakedKeyLighting`]), with asset ids derived from
//! the world's: `baked_lighting/<cell>` and `baked_lighting/<cell>/<key>`. The bytes are a pure
//! function of the bake's results (which the derived-data cache keys and the double-cook
//! checks), so they are the same on every machine and worker count; no cook step is added, and
//! no step's version or bytes change.

use euc_asset_db::AssetId;
use euc_lighting::baked_cells::{
    BakedAtlasLayout, BakedCellLighting, BakedChannelLight, BakedKeyLighting, BakedProbeGrid,
    BakedReceiver, BAKED_LIGHTING_KEY_NAME, BAKED_LIGHTING_NAME,
};
use euc_math::Vec3;
use euc_world::{payload_kind_hash, CellId, PayloadRecord};

use crate::cell::CellBake;
use crate::BakeError;

/// One payload of a cell, its manifest record and its bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct CellPayload {
    pub cell: CellId,
    pub record: PayloadRecord,
    pub bytes: Vec<u8>,
}

/// The asset of a cell's baked lighting index: a sub-asset of `world`.
pub fn baked_lighting_asset(world: AssetId, cell: CellId) -> AssetId {
    AssetId::derive(world, &format!("baked_lighting/{cell}"))
}

/// The asset of one time key's baked lighting of a cell.
pub fn baked_lighting_key_asset(world: AssetId, cell: CellId, key: usize) -> AssetId {
    AssetId::derive(world, &format!("baked_lighting/{cell}/{key}"))
}

fn payload(cell: CellId, kind: &str, asset: AssetId, bytes: Vec<u8>) -> CellPayload {
    CellPayload {
        cell,
        record: PayloadRecord {
            kind: payload_kind_hash(kind),
            layer: None,
            asset,
            level: 0,
            stored_bytes: bytes.len() as u32,
            raw_bytes: bytes.len() as u32,
        },
        bytes,
    }
}

/// The payloads of one cell's bake: its index, then a key payload a time key. `keys` names each
/// key by the unit direction toward the sun at its time (below the horizon for a night key), as
/// the run time's blend picks keys by it (LGT-36).
pub fn baked_cell_payloads(
    world: AssetId,
    bake: &CellBake,
    keys: &[Vec3],
) -> Result<Vec<CellPayload>, BakeError> {
    let cell = bake.cell;
    let bad = |why: String| BakeError::BadSettings(format!("cell {cell}: {why}"));
    if keys.len() != bake.probes.len() {
        return Err(bad(format!(
            "{} key directions for {} baked keys",
            keys.len(),
            bake.probes.len()
        )));
    }
    if !bake.lightmaps.is_empty() && bake.lightmaps.len() != keys.len() {
        return Err(bad("a lightmap a key or none".into()));
    }
    let probes = bake.probes.first().map(|p| BakedProbeGrid::of(&p.volume));
    let lightmap = bake
        .lightmaps
        .first()
        .map(|l| BakedAtlasLayout::of(&l.lightmap));
    let points = probes
        .map(|p| p.shadow_points)
        .into_iter()
        .chain(lightmap.as_ref().map(|l| l.shadow_points))
        .max()
        .unwrap_or(0) as usize;
    let index = BakedCellLighting {
        keys: keys.iter().map(|k| k.normalize_or_zero()).collect(),
        key_assets: (0..keys.len())
            .map(|k| baked_lighting_key_asset(world, cell, k).0)
            .collect(),
        probes,
        receivers: if lightmap.is_some() {
            bake.receiver_instances
                .iter()
                .enumerate()
                .map(|(rect, instance)| BakedReceiver {
                    instance: *instance,
                    rect: rect as u32,
                })
                .collect()
        } else {
            Vec::new()
        },
        casters: if lightmap.is_some() {
            bake.caster_instances.clone()
        } else {
            Vec::new()
        },
        lightmap,
        channel_lights: bake
            .channel_lights
            .iter()
            .take(points)
            .map(|(c, index, position)| BakedChannelLight {
                cell: c.to_bits(),
                index: *index,
                position: *position,
            })
            .collect(),
    };
    index
        .check()
        .map_err(|e| bad(format!("the baked lighting index: {e}")))?;
    let mut out = vec![payload(
        cell,
        BAKED_LIGHTING_NAME,
        baked_lighting_asset(world, cell),
        index.encode(),
    )];
    for k in 0..keys.len() {
        let key = BakedKeyLighting {
            key: k as u8,
            probes: Some(bake.probes[k].volume.clone()),
            lightmap: bake.lightmaps.get(k).map(|l| l.lightmap.clone()),
        };
        index
            .check_key(&key)
            .map_err(|e| bad(format!("key {k}: {e}")))?;
        out.push(payload(
            cell,
            BAKED_LIGHTING_KEY_NAME,
            baked_lighting_key_asset(world, cell, k),
            key.encode(),
        ));
    }
    Ok(out)
}

/// The key directions of a bake's time keys: each key's sun, or `to_sun[k]` where given (a
/// night key baked without a sun needs one).
pub fn key_directions(
    keys: &[crate::cell::TimeKey],
    to_sun: &[Option<Vec3>],
) -> Result<Vec<Vec3>, BakeError> {
    keys.iter()
        .enumerate()
        .map(|(k, key)| {
            to_sun
                .get(k)
                .copied()
                .flatten()
                .or(key
                    .sun
                    .map(|s| Vec3::new(s.direction[0], s.direction[1], s.direction[2])))
                .filter(|d| d.length() > 1e-6)
                .map(|d| d.normalize_or_zero())
                .ok_or_else(|| {
                    BakeError::BadSettings(format!(
                        "time key {k} has no sun: give the direction toward the sun at its time"
                    ))
                })
        })
        .collect()
}
