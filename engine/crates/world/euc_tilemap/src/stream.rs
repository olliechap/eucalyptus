//! Which square regions of an endless 2D map to have loaded round a point (TILE-12).
//!
//! A [`StreamedGrid`] keeps the set of loaded region keys. Each [`StreamedGrid::update`] lists
//! the regions that came within the load radius (to generate or read, and add to the collision
//! world with `CollisionWorld::insert_chunk`) and those that went beyond the unload radius (to
//! save and drop). The gap between the radii keeps a player walking along a region edge from
//! loading and unloading it every tick. It is bookkeeping only: what a region holds is the
//! game's.

use std::collections::BTreeSet;

use euc_math::Vec2;

use crate::TilemapError;

/// The most regions one update may consider on a side of its square, so a radius typo cannot
/// visit billions of keys.
pub const MAX_STREAM_SPAN: u32 = 1024;

/// What one [`StreamedGrid::update`] changed: regions to load, nearest first (ties in key
/// order), and regions to unload, in key order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamChanges {
    pub load: Vec<(i32, i32)>,
    pub unload: Vec<(i32, i32)>,
}

impl StreamChanges {
    pub fn is_empty(&self) -> bool {
        self.load.is_empty() && self.unload.is_empty()
    }
}

/// Square regions of `region_size` metres, loaded while any part of one is within
/// `load_radius` of the centre and unloaded once all of it is beyond `unload_radius`.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedGrid {
    region_size: f32,
    load_radius: f32,
    unload_radius: f32,
    loaded: BTreeSet<(i32, i32)>,
}

impl StreamedGrid {
    /// Fails unless the size and radii are finite, the size positive, the load radius not
    /// negative, the unload radius at least the load radius, and the unload square at most
    /// [`MAX_STREAM_SPAN`] regions across.
    pub fn new(
        region_size: f32,
        load_radius: f32,
        unload_radius: f32,
    ) -> Result<Self, TilemapError> {
        let ok = region_size.is_finite()
            && region_size > 0.0
            && load_radius.is_finite()
            && load_radius >= 0.0
            && unload_radius.is_finite()
            && unload_radius >= load_radius;
        if !ok {
            return Err(TilemapError::Stream(format!(
                "regions of {region_size} m loaded within {load_radius} m and unloaded beyond \
                 {unload_radius} m: the size must be positive and 0 <= load <= unload"
            )));
        }
        if 2.0 * unload_radius / region_size + 2.0 > MAX_STREAM_SPAN as f32 {
            return Err(TilemapError::Stream(format!(
                "an unload radius of {unload_radius} m spans more than {MAX_STREAM_SPAN} \
                 regions of {region_size} m"
            )));
        }
        Ok(Self {
            region_size,
            load_radius,
            unload_radius,
            loaded: BTreeSet::new(),
        })
    }

    pub fn region_size(&self) -> f32 {
        self.region_size
    }

    /// The region holding `pos`.
    pub fn region_at(&self, pos: Vec2) -> (i32, i32) {
        (
            (pos.x / self.region_size).floor() as i32,
            (pos.y / self.region_size).floor() as i32,
        )
    }

    /// A region's corner nearest the origin, and its far corner, in metres.
    pub fn region_bounds(&self, key: (i32, i32)) -> (Vec2, Vec2) {
        let s = self.region_size;
        let min = Vec2::new(key.0 as f32 * s, key.1 as f32 * s);
        (min, min + Vec2::splat(s))
    }

    /// How far `pos` is from the nearest point of region `key`: 0 inside it.
    pub fn distance(&self, key: (i32, i32), pos: Vec2) -> f32 {
        let (min, max) = self.region_bounds(key);
        let dx = (min.x - pos.x).max(0.0).max(pos.x - max.x);
        let dy = (min.y - pos.y).max(0.0).max(pos.y - max.y);
        (dx * dx + dy * dy).sqrt()
    }

    pub fn is_loaded(&self, key: (i32, i32)) -> bool {
        self.loaded.contains(&key)
    }

    /// The loaded regions, in key order.
    pub fn loaded(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.loaded.iter().copied()
    }

    /// Marks a region not loaded without listing it, for a game that dropped it itself; the
    /// next update lists it to load again if it is in range.
    pub fn forget(&mut self, key: (i32, i32)) -> bool {
        self.loaded.remove(&key)
    }

    /// Fills `changes` (cleared first) with what moving the centre to `center` loads and
    /// unloads, and counts the loads as loaded. A centre that is not finite changes nothing.
    pub fn update(&mut self, center: Vec2, changes: &mut StreamChanges) {
        changes.load.clear();
        changes.unload.clear();
        if !(center.x.is_finite() && center.y.is_finite()) {
            return;
        }
        for &key in &self.loaded {
            if self.distance(key, center) > self.unload_radius {
                changes.unload.push(key);
            }
        }
        for key in &changes.unload {
            self.loaded.remove(key);
        }
        let lo = self.region_at(center - Vec2::splat(self.load_radius));
        let hi = self.region_at(center + Vec2::splat(self.load_radius));
        let mut found: Vec<(f32, (i32, i32))> = Vec::new();
        for y in lo.1..=hi.1 {
            for x in lo.0..=hi.0 {
                let key = (x, y);
                if self.loaded.contains(&key) {
                    continue;
                }
                let d = self.distance(key, center);
                if d <= self.load_radius {
                    found.push((d, key));
                }
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (_, key) in found {
            self.loaded.insert(key);
            changes.load.push(key);
        }
    }
}
