//! A cell bake's results as cell payloads (LGT-37): what `light bake --list` lists in
//! the world's manifest beside the cell's other payloads, so the run time streams baked lighting with the cell.
//!
//! Per baked cell, one `baked_lighting` index ([`BakedCellLighting`]) and one
//! `baked_lighting_key` payload a time key ([`BakedKeyLighting`]), with asset ids derived from
//! the world's: `baked_lighting/<cell>` and `baked_lighting/<cell>/<key>`. The bytes are a pure
//! function of the bake's results (which the derived-data cache keys and the double-cook
//! checks), so they are the same on every machine and worker count; no cook step is added, and
//! no step's version or bytes change.
//!
//! An interior gets the same two kinds (WPART-46), for its own probes (LGT-67) and its atlas:
//! `baked_lighting/interior/<id>` and `baked_lighting/interior/<id>/<key>`.
//!
//! A cell with baked captures also gets a `reflection_captures` index ([`StreamedCaptures`]) and
//! its captures' `reflection_capture` parts (LGT-27, [`capture_payloads`]):
//! `reflection_captures/<cell>`, `reflection_capture/<cell>/<index>` (a capture's base) and
//! `reflection_capture/<cell>/<index>/<key>` (a relit capture's sun term of key `key`).

use euc_asset_db::AssetId;
use euc_lighting::baked_cells::{
    BakedAtlasLayout, BakedCellLighting, BakedChannelLight, BakedKeyLighting, BakedProbeGrid,
    BakedReceiver, BAKED_LIGHTING_KEY_NAME, BAKED_LIGHTING_NAME,
};
use euc_lighting::streamed_captures::{
    split_capture, StreamedCapture, StreamedCaptures, REFLECTION_CAPTURES_NAME,
    REFLECTION_CAPTURE_NAME,
};
use euc_math::{Vec3, WorldPos};
use euc_world::{payload_kind_hash, CellId, InteriorId, PayloadRecord};

use crate::cell::{CellBake, InteriorBake};
use crate::lightmap::LightmapCook;
use crate::{BakeError, ProbeBakeCook};

/// One payload of a cell, its manifest record and its bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct CellPayload {
    pub cell: CellId,
    pub record: PayloadRecord,
    pub bytes: Vec<u8>,
}

/// One payload of an interior, its manifest record and its bytes (WPART-46).
#[derive(Clone, Debug, PartialEq)]
pub struct InteriorPayload {
    pub interior: InteriorId,
    pub record: PayloadRecord,
    pub bytes: Vec<u8>,
}

/// The asset of an interior's baked lighting index: a sub-asset of `world`.
pub fn interior_baked_lighting_asset(world: AssetId, interior: InteriorId) -> AssetId {
    AssetId::derive(world, &format!("baked_lighting/interior/{}", interior.0))
}

/// The asset of one time key's baked lighting of an interior.
pub fn interior_baked_lighting_key_asset(
    world: AssetId,
    interior: InteriorId,
    key: usize,
) -> AssetId {
    let path = format!("baked_lighting/interior/{}/{key}", interior.0);
    AssetId::derive(world, &path)
}

/// The asset of a cell's baked lighting index: a sub-asset of `world`.
pub fn baked_lighting_asset(world: AssetId, cell: CellId) -> AssetId {
    AssetId::derive(world, &format!("baked_lighting/{cell}"))
}

/// The asset of one time key's baked lighting of a cell.
pub fn baked_lighting_key_asset(world: AssetId, cell: CellId, key: usize) -> AssetId {
    AssetId::derive(world, &format!("baked_lighting/{cell}/{key}"))
}

/// The asset of a cell's reflection capture index (LGT-27).
pub fn reflection_captures_asset(world: AssetId, cell: CellId) -> AssetId {
    AssetId::derive(world, &format!("reflection_captures/{cell}"))
}

/// The asset of a capture's part: its base (`key` `None`) or its sun term of key `key`.
pub fn capture_part_asset(world: AssetId, cell: CellId, index: u32, key: Option<usize>) -> AssetId {
    match key {
        None => AssetId::derive(world, &format!("reflection_capture/{cell}/{index}")),
        Some(k) => AssetId::derive(world, &format!("reflection_capture/{cell}/{index}/{k}")),
    }
}

fn record(kind: &str, asset: AssetId, bytes: &[u8]) -> PayloadRecord {
    PayloadRecord {
        kind: payload_kind_hash(kind),
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes.len() as u32,
        raw_bytes: bytes.len() as u32,
    }
}

fn payload(cell: CellId, kind: &str, asset: AssetId, bytes: Vec<u8>) -> CellPayload {
    CellPayload {
        cell,
        record: record(kind, asset, &bytes),
        bytes,
    }
}

/// The streamed reflection captures of one cell's bake (LGT-27): its `reflection_captures`
/// index, then each capture's parts, the base then a sun term a key; nothing for a cell without
/// baked captures. The capture at position `n` of `bake.captures` is the cell's authored
/// capture `n`. Every relit capture of a cell must have the same sun keys (the cell bake gives
/// them the bake's).
pub fn capture_payloads(world: AssetId, bake: &CellBake) -> Result<Vec<CellPayload>, BakeError> {
    let cell = bake.cell;
    let bad = |why: String| BakeError::BadSettings(format!("cell {cell}: {why}"));
    if bake.captures.is_empty() {
        return Ok(Vec::new());
    }
    let sun_keys: Vec<Vec3> = bake
        .captures
        .iter()
        .find_map(|c| c.capture.terms())
        .map(|t| t.sun_keys.clone())
        .unwrap_or_default();
    let mut index = StreamedCaptures {
        sun_keys: sun_keys.clone(),
        captures: Vec::with_capacity(bake.captures.len()),
    };
    let mut parts = Vec::new();
    for (n, cook) in bake.captures.iter().enumerate() {
        let n = n as u32;
        let capture = &cook.capture;
        let relit = capture.terms().is_some();
        if capture.terms().is_some_and(|t| t.sun_keys != sun_keys) {
            return Err(bad("the cell's relit captures have other sun keys".into()));
        }
        let (base, keys) = split_capture(capture);
        let entry = StreamedCapture {
            index: n,
            desc: capture.desc,
            encoding: capture.encoding(),
            relit,
            base_asset: capture_part_asset(world, cell, n, None).0,
            key_assets: (0..keys.len())
                .map(|k| capture_part_asset(world, cell, n, Some(k)).0)
                .collect(),
        };
        parts.push(payload(
            cell,
            REFLECTION_CAPTURE_NAME,
            AssetId(entry.base_asset),
            base.to_bytes(),
        ));
        for (k, term) in keys.iter().enumerate() {
            parts.push(payload(
                cell,
                REFLECTION_CAPTURE_NAME,
                AssetId(entry.key_assets[k]),
                term.to_bytes(),
            ));
        }
        index.captures.push(entry);
    }
    // Relit or not, a cell without relit captures lists no keys.
    if !index.captures.iter().any(|c| c.relit) {
        index.sun_keys.clear();
    }
    index
        .check()
        .map_err(|e| bad(format!("the reflection capture index: {e}")))?;
    let mut out = vec![payload(
        cell,
        REFLECTION_CAPTURES_NAME,
        reflection_captures_asset(world, cell),
        index.encode(),
    )];
    out.extend(parts);
    Ok(out)
}

/// The payloads of one cell's bake: its index, then a key payload a time key, then its streamed
/// reflection captures ([`capture_payloads`]) when it baked any. `keys` names each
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
    let baked = Baked {
        probes: &bake.probes,
        lightmaps: &bake.lightmaps,
        receiver_instances: &bake.receiver_instances,
        caster_instances: &bake.caster_instances,
        channel_lights: &bake.channel_lights,
    };
    let assets = (0..keys.len())
        .map(|k| baked_lighting_key_asset(world, cell, k))
        .collect();
    let asset = baked_lighting_asset(world, cell);
    let mut out: Vec<CellPayload> = baked
        .payloads(asset, assets, keys)
        .map_err(bad)?
        .into_iter()
        .map(|(record, bytes)| CellPayload {
            cell,
            record,
            bytes,
        })
        .collect();
    out.extend(capture_payloads(world, bake)?);
    Ok(out)
}

/// The payloads of one interior's bake (WPART-46): its index, then a key payload a time key; nothing
/// for an interior with neither probes nor lightmaps. `keys` as [`baked_cell_payloads`] takes
/// them.
pub fn baked_interior_payloads(
    world: AssetId,
    bake: &InteriorBake,
    keys: &[Vec3],
) -> Result<Vec<InteriorPayload>, BakeError> {
    let interior = bake.interior;
    let bad = |why: String| BakeError::BadSettings(format!("interior {}: {why}", interior.0));
    for baked in [bake.probes.len(), bake.lightmaps.len()] {
        if baked != 0 && baked != keys.len() {
            return Err(bad(format!(
                "{} key directions for {baked} baked keys",
                keys.len()
            )));
        }
    }
    if bake.probes.is_empty() && bake.lightmaps.is_empty() {
        return Ok(Vec::new());
    }
    let baked = Baked {
        probes: &bake.probes,
        lightmaps: &bake.lightmaps,
        receiver_instances: &bake.receiver_instances,
        caster_instances: &bake.caster_instances,
        channel_lights: &bake.channel_lights,
    };
    let assets = (0..keys.len())
        .map(|k| interior_baked_lighting_key_asset(world, interior, k))
        .collect();
    let asset = interior_baked_lighting_asset(world, interior);
    let payloads = baked.payloads(asset, assets, keys).map_err(bad)?;
    Ok(payloads
        .into_iter()
        .map(|(record, bytes)| InteriorPayload {
            interior,
            record,
            bytes,
        })
        .collect())
}

/// What a cell's or an interior's `baked_lighting` payloads are made of.
struct Baked<'a> {
    /// A volume a key, or none.
    probes: &'a [ProbeBakeCook],
    /// An atlas a key, or none.
    lightmaps: &'a [LightmapCook],
    receiver_instances: &'a [u32],
    caster_instances: &'a [u32],
    channel_lights: &'a [(CellId, u32, WorldPos)],
}

impl Baked<'_> {
    /// The index, as `asset`, then each key's payload, as `key_assets`.
    fn payloads(
        &self,
        asset: AssetId,
        key_assets: Vec<AssetId>,
        keys: &[Vec3],
    ) -> Result<Vec<(PayloadRecord, Vec<u8>)>, String> {
        let probes = self.probes.first().map(|p| BakedProbeGrid::of(&p.volume));
        let lightmap = self
            .lightmaps
            .first()
            .map(|l| BakedAtlasLayout::of(&l.lightmap));
        let points = probes
            .map(|p| p.shadow_points)
            .into_iter()
            .chain(lightmap.as_ref().map(|l| l.shadow_points))
            .max()
            .unwrap_or(0) as usize;
        let (mut receivers, mut casters) = (Vec::new(), Vec::new());
        if lightmap.is_some() {
            let rects = self.receiver_instances.iter().enumerate();
            receivers = rects
                .map(|(rect, instance)| BakedReceiver {
                    instance: *instance,
                    rect: rect as u32,
                })
                .collect();
            casters = self.caster_instances.to_vec();
        }
        let index = BakedCellLighting {
            keys: keys.iter().map(|k| k.normalize_or_zero()).collect(),
            key_assets: key_assets.iter().map(|a| a.0).collect(),
            probes,
            receivers,
            casters,
            lightmap,
            channel_lights: self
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
            .map_err(|e| format!("the baked lighting index: {e}"))?;
        let bytes = index.encode();
        let mut out = vec![(record(BAKED_LIGHTING_NAME, asset, &bytes), bytes)];
        for (k, asset) in key_assets.into_iter().enumerate() {
            let key = BakedKeyLighting {
                key: k as u8,
                probes: self.probes.get(k).map(|p| p.volume.clone()),
                lightmap: self.lightmaps.get(k).map(|l| l.lightmap.clone()),
            };
            index.check_key(&key).map_err(|e| format!("key {k}: {e}"))?;
            let bytes = key.encode();
            out.push((record(BAKED_LIGHTING_KEY_NAME, asset, &bytes), bytes));
        }
        Ok(out)
    }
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
