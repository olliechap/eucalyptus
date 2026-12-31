//! The world cook's static lights and reflection captures (LGT-68): [`build_static_lighting`]
//! turns those a world file lists into one `static_lighting` payload ([`StaticLighting`], `MSLG`)
//! for each cell that has any, which `eucalyptus-cook light bake` reads.
//!
//! A light in an interior is its host cell's: the smallest interior that holds it says which. Any
//! other light, and every capture, is in the leaf cell under it, since only leaf cells bake
//! captures. Neither changes its cell's height range, which says how many layers of probes the
//! cell has.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_math::WorldPos;
use euc_world::{
    CellId, GridDesc, PayloadRecord, StaticCapture, StaticLight, StaticLighting,
    STATIC_LIGHTING_KIND, STATIC_LIGHTING_NAME,
};

use crate::{InteriorDesc, ManifestBuilder};

/// One cell's cooked `static_lighting` payload.
#[derive(Clone, PartialEq, Debug)]
pub struct StaticLightingPayload {
    pub cell: CellId,
    /// A sub-asset of the world: [`static_lighting_asset_id`].
    pub asset: AssetId,
    /// The encoded [`StaticLighting`].
    pub bytes: Vec<u8>,
    pub lights: usize,
    pub captures: usize,
}

/// Result of [`build_static_lighting`].
#[derive(Clone, PartialEq, Debug, Default)]
pub struct StaticLightingBuild {
    /// In manifest order ([`CellId::morton_key`]).
    pub payloads: Vec<StaticLightingPayload>,
}

/// The asset id of a cell's `static_lighting` payload: the sub-asset `static_lighting/<cell>` of
/// `world`.
pub fn static_lighting_asset_id(world: AssetId, cell: CellId) -> AssetId {
    AssetId::derive(world, &format!("{STATIC_LIGHTING_NAME}/{cell}"))
}

/// Cooks the `static_lighting` payloads of the world `world` on `grid`: one a cell that has a light
/// or a capture. An error names the list and the entry's number in it, from 0.
pub fn build_static_lighting(
    grid: &GridDesc,
    world: AssetId,
    interiors: &[InteriorDesc],
    lights: &[StaticLight],
    captures: &[StaticCapture],
) -> Result<StaticLightingBuild, String> {
    let inside = |position: WorldPos| {
        if grid.world_bounds().contains_point(position) {
            Ok(())
        } else {
            Err("its position is outside of the world".to_string())
        }
    };
    // Keyed by Morton key first, so the payloads come in manifest order.
    let mut cells: BTreeMap<(u64, CellId), (Vec<StaticLight>, Vec<StaticCapture>)> =
        BTreeMap::new();
    for (i, light) in lights.iter().enumerate() {
        inside(light.position)
            .and_then(|()| light.check())
            .map_err(|why| format!("lights, entry {i}: {why}"))?;
        let cell = light_cell(grid, interiors, light.position);
        let entry = cells.entry((cell.morton_key(), cell)).or_default();
        entry.0.push(*light);
    }
    for (i, capture) in captures.iter().enumerate() {
        inside(capture.position)
            .and_then(|()| capture.check())
            .map_err(|why| format!("captures, entry {i}: {why}"))?;
        let cell = CellId::from_world(capture.position, 0, grid);
        let entry = cells.entry((cell.morton_key(), cell)).or_default();
        entry.1.push(*capture);
    }
    let mut payloads = Vec::with_capacity(cells.len());
    for ((_, cell), (lights, captures)) in cells {
        let (light_count, capture_count) = (lights.len(), captures.len());
        payloads.push(StaticLightingPayload {
            cell,
            asset: static_lighting_asset_id(world, cell),
            bytes: StaticLighting::new(lights, captures)
                .encode()
                .map_err(|e| format!("cell {cell}: {e}"))?,
            lights: light_count,
            captures: capture_count,
        });
    }
    Ok(StaticLightingBuild { payloads })
}

/// The cell whose payload holds a light at `position`: the host of the smallest interior round it,
/// the one with the lower id among equals, else the leaf cell under it.
fn light_cell(grid: &GridDesc, interiors: &[InteriorDesc], position: WorldPos) -> CellId {
    let volume = |room: &InteriorDesc| {
        let size = room.bounds.size();
        size.x * size.y * size.z
    };
    interiors
        .iter()
        .filter(|room| room.bounds.contains_point(position))
        .min_by(|a, b| {
            volume(a)
                .total_cmp(&volume(b))
                .then_with(|| a.id.cmp(&b.id))
        })
        .map_or_else(
            || CellId::from_world(position, 0, grid),
            |room| grid.assign(room.bounds).cell,
        )
}

impl StaticLightingBuild {
    /// Lists every payload in the world manifest as its cell's `static_lighting` payload.
    pub fn add_to_manifest(&self, manifest: &mut ManifestBuilder) {
        for payload in &self.payloads {
            let len = payload.bytes.len() as u32;
            manifest.add_payload(
                payload.cell,
                PayloadRecord {
                    kind: STATIC_LIGHTING_KIND,
                    layer: None,
                    asset: payload.asset,
                    level: 0,
                    stored_bytes: len,
                    raw_bytes: len,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{DAabb, DVec3, Quat, Vec3};
    use euc_world::{InteriorId, StaticLightShape};

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn lamp(position: WorldPos) -> StaticLight {
        StaticLight {
            position,
            rotation: Quat::IDENTITY,
            color: [1.0; 3],
            intensity: 800.0,
            shape: StaticLightShape::Point,
            two_sided: false,
        }
    }

    fn capture(position: WorldPos) -> StaticCapture {
        StaticCapture {
            position,
            centre: position,
            half_extents: Vec3::ONE,
            rotation: Quat::IDENTITY,
            blend_m: 1.0,
            face_size: 128,
        }
    }

    fn room(id: u32, low: [f64; 3], high: [f64; 3]) -> InteriorDesc {
        InteriorDesc {
            id: InteriorId(id),
            bounds: DAabb {
                min: at(low[0], low[1], low[2]),
                max: at(high[0], high[1], high[2]),
            },
        }
    }

    #[test]
    fn lights_find_their_cells() {
        let grid = GridDesc::new(16.0, 3, 4, 64.0).unwrap();
        // A hall wider than a leaf cell, and a closet in it, whose twin has a higher id.
        let hall = room(3, [2.0, 0.0, 2.0], [26.0, 4.0, 14.0]);
        let closet = room(5, [20.0, 0.0, 4.0], [23.0, 3.0, 7.0]);
        let twin = room(6, [20.0, 0.0, 4.0], [23.0, 3.0, 7.0]);
        let host = grid.assign(hall.bounds).cell;
        let leaf = |x| CellId::new(0, x, 8, 0).unwrap();
        assert_eq!(host.level(), 1);
        assert_eq!(grid.assign(closet.bounds).cell, leaf(9));

        let lights = [
            lamp(at(4.0, 6.0, 4.0)),
            lamp(at(8.0, 3.0, 8.0)),
            lamp(at(21.0, 2.0, 5.0)),
            // Just over the hall's ceiling.
            lamp(at(25.0, 4.001, 8.0)),
            lamp(at(40.0, 2.0, 3.0)),
        ];
        let captures = [capture(at(8.0, 1.5, 8.0)), capture(at(21.0, 1.5, 5.0))];
        let rooms = [twin, hall, closet];
        let build = build_static_lighting(&grid, AssetId(7), &rooms, &lights, &captures).unwrap();
        let mut got: Vec<(CellId, Vec<f64>, usize)> = Vec::new();
        for payload in &build.payloads {
            let held = StaticLighting::decode(&payload.bytes).unwrap();
            assert_eq!(
                payload.asset,
                static_lighting_asset_id(AssetId(7), payload.cell)
            );
            assert_eq!(payload.lights, held.lights.len());
            assert_eq!(payload.captures, held.captures.len());
            let mut xs: Vec<f64> = held.lights.iter().map(|l| l.position.0.x).collect();
            xs.sort_by(f64::total_cmp);
            got.push((payload.cell, xs, payload.captures));
        }
        let mut want = vec![
            (leaf(8), vec![4.0], 1),
            (leaf(9), vec![21.0, 25.0], 1),
            (leaf(10), vec![40.0], 0),
            (host, vec![8.0], 0),
        ];
        want.sort_by_key(|(cell, ..)| cell.morton_key());
        assert_eq!(got, want);
    }

    #[test]
    fn bad_lights_are_named() {
        let grid = GridDesc::new(16.0, 3, 4, 64.0).unwrap();
        let good = lamp(at(4.0, 6.0, 4.0));
        let said = |lights: &[StaticLight], captures: &[StaticCapture]| {
            build_static_lighting(&grid, AssetId(7), &[], lights, captures).unwrap_err()
        };
        let mut far = good;
        far.position.0.x = 129.0;
        assert_eq!(
            said(&[good, far], &[]),
            "lights, entry 1: its position is outside of the world"
        );
        let mut nowhere = good;
        nowhere.position.0.z = f64::NAN;
        assert!(said(&[nowhere], &[]).contains("outside of the world"));
        let disc = StaticLight {
            shape: StaticLightShape::Disc { radius: 0.0 },
            ..good
        };
        assert!(said(&[good, good, disc], &[]).starts_with("lights, entry 2: "));
        let dark = StaticLight {
            intensity: f32::NAN,
            ..good
        };
        assert!(said(&[dark], &[]).starts_with("lights, entry 0: "));
        let mut odd = capture(at(4.0, 1.0, 4.0));
        odd.face_size = 100;
        assert!(said(&[good], &[odd]).starts_with("captures, entry 0: a capture's face size"));
    }
}
