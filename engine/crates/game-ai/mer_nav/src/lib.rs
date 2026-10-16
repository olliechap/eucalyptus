//! Navigation meshes: an offline bake from triangle geometry, a saved `.mnav` format, and
//! queries for the nearest point, paths with a corridor and string pulling, and random
//! reachable points for crowds.
//!
//! Tiles are baked one at a time and are not stitched to each other yet, so paths stay
//! within one tile.

#![forbid(unsafe_code)]

mod build;
mod format;
mod query;

use std::sync::Arc;

use mer_math::{Vec3, WorldPos};
use thiserror::Error;

pub use build::{bake_tile, NavBuildConfig, NavGeometry, PolyMode};
pub use format::{MNAV_EXTENSION, MNAV_VERSION};
pub use query::PathCorridor;

/// A polygon handle: 24-bit tile slot, 16-bit tile generation, 16-bit polygon index and
/// 8-bit layer. A handle into a removed tile stops resolving.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PolyRef(u64);

impl PolyRef {
    fn new(slot: u32, generation: u16, poly: u16, layer: NavLayer) -> Self {
        Self(
            (u64::from(slot & 0xff_ffff) << 40)
                | (u64::from(generation) << 24)
                | (u64::from(poly) << 8)
                | u64::from(layer.0),
        )
    }

    pub fn to_bits(self) -> u64 {
        self.0
    }

    pub fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    pub fn tile_slot(self) -> u32 {
        (self.0 >> 40) as u32
    }

    pub fn generation(self) -> u16 {
        (self.0 >> 24) as u16
    }

    pub fn poly(self) -> u16 {
        (self.0 >> 8) as u16
    }

    pub fn layer(self) -> NavLayer {
        NavLayer(self.0 as u8)
    }
}

/// One navmesh per agent profile.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct NavLayer(pub u8);

/// Surface type of a polygon, below 64.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct AreaId(pub u8);

impl AreaId {
    pub const WALKABLE: Self = Self(0);
    /// Returned for a handle that no longer resolves.
    pub const NULL: Self = Self(u8::MAX);
}

/// Where a tile sits. World partition cells are not wired in yet, so tiles are keyed by grid
/// coordinates and layer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NavTileKey {
    pub x: i32,
    pub z: i32,
    pub layer: NavLayer,
}

/// The agent a navmesh is baked for.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentProfile {
    pub name: String,
    pub radius_m: f32,
    pub height_m: f32,
    pub max_step_m: f32,
    pub max_slope_rad: f32,
    pub layer: NavLayer,
}

impl Default for AgentProfile {
    fn default() -> Self {
        Self {
            name: "Human".into(),
            radius_m: 0.4,
            height_m: 1.8,
            max_step_m: 0.4,
            max_slope_rad: 45f32.to_radians(),
            layer: NavLayer(0),
        }
    }
}

impl AgentProfile {
    pub fn validate(&self) -> Result<(), NavError> {
        let ok = |v: f32| v.is_finite() && v >= 0.0;
        if !(ok(self.radius_m) && ok(self.max_step_m) && ok(self.height_m) && self.height_m > 0.0) {
            return Err(NavError::BadProfile(format!(
                "{}: sizes must be finite, height above 0",
                self.name
            )));
        }
        if !(self.max_slope_rad.is_finite()
            && self.max_slope_rad > 0.0
            && self.max_slope_rad < std::f32::consts::FRAC_PI_2)
        {
            return Err(NavError::BadProfile(format!(
                "{}: slope must be between 0 and 90 degrees",
                self.name
            )));
        }
        Ok(())
    }
}

/// Which areas a query may use and what they cost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueryFilter {
    /// Bit per area that may be used.
    pub include: u64,
    /// Bit per area that may not, even when included.
    pub exclude: u64,
    /// Cost multiplier per area.
    pub area_cost: [f32; 64],
}

impl Default for QueryFilter {
    fn default() -> Self {
        Self {
            include: u64::MAX,
            exclude: 0,
            area_cost: [1.0; 64],
        }
    }
}

impl QueryFilter {
    pub fn passes(&self, area: AreaId) -> bool {
        area.0 < 64 && self.include & (1 << area.0) != 0 && self.exclude & (1 << area.0) == 0
    }

    fn cost(&self, area: AreaId) -> f32 {
        let c = self
            .area_cost
            .get(usize::from(area.0))
            .copied()
            .unwrap_or(1.0);
        if c.is_finite() && c > 0.0 {
            c
        } else {
            1.0
        }
    }
}

/// A convex polygon of a tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavPoly {
    pub first_vert: u32,
    pub vert_count: u8,
    pub area: AreaId,
    pub first_link: u32,
    pub link_count: u16,
}

/// A shared edge segment from one polygon to another, in tile-local metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavPortal {
    pub to: u16,
    pub a: [f32; 3],
    pub b: [f32; 3],
}

/// A baked tile. Geometry is tile-local `f32` around a `WorldPos` origin.
#[derive(Clone, Debug, PartialEq)]
pub struct NavTile {
    key: NavTileKey,
    origin: WorldPos,
    agent: AgentProfile,
    pub(crate) verts: Vec<[f32; 3]>,
    pub(crate) polys: Vec<NavPoly>,
    pub(crate) links: Vec<NavPortal>,
    /// Connected component per polygon; derived, not saved.
    pub(crate) components: Vec<u32>,
}

impl NavTile {
    pub(crate) fn empty(key: NavTileKey, origin: WorldPos, agent: &AgentProfile) -> Self {
        Self {
            key,
            origin,
            agent: agent.clone(),
            verts: Vec::new(),
            polys: Vec::new(),
            links: Vec::new(),
            components: Vec::new(),
        }
    }

    /// Computes connected components.
    pub(crate) fn finish(&mut self) {
        let n = self.polys.len();
        let mut parent: Vec<u32> = (0..n as u32).collect();
        fn root(parent: &mut [u32], mut i: u32) -> u32 {
            while parent[i as usize] != i {
                parent[i as usize] = parent[parent[i as usize] as usize];
                i = parent[i as usize];
            }
            i
        }
        for (p, poly) in self.polys.iter().enumerate() {
            for link in self.links_of(poly) {
                let (a, b) = (
                    root(&mut parent, p as u32),
                    root(&mut parent, u32::from(link.to)),
                );
                if a != b {
                    parent[a.max(b) as usize] = a.min(b);
                }
            }
        }
        self.components = (0..n as u32).map(|i| root(&mut parent, i)).collect();
    }

    pub fn key(&self) -> NavTileKey {
        self.key
    }

    pub fn origin(&self) -> WorldPos {
        self.origin
    }

    /// The agent the tile was baked for.
    pub fn agent(&self) -> &AgentProfile {
        &self.agent
    }

    pub fn poly_count(&self) -> u32 {
        self.polys.len() as u32
    }

    pub fn polys(&self) -> &[NavPoly] {
        &self.polys
    }

    /// A polygon's vertices in tile-local metres.
    pub fn poly_verts(&self, poly: &NavPoly) -> &[[f32; 3]] {
        let start = poly.first_vert as usize;
        &self.verts[start..start + usize::from(poly.vert_count)]
    }

    pub fn links_of(&self, poly: &NavPoly) -> &[NavPortal] {
        let start = poly.first_link as usize;
        &self.links[start..start + usize::from(poly.link_count)]
    }

    /// Number of connected components.
    pub fn component_count(&self) -> usize {
        let mut roots: Vec<u32> = self.components.clone();
        roots.sort_unstable();
        roots.dedup();
        roots.len()
    }

    /// FNV-1a of the saved bytes; the same bake gives the same hash.
    pub fn content_hash(&self) -> u64 {
        let mut bytes = Vec::new();
        format::write_tile(self, &mut bytes);
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    pub(crate) fn local(&self, pos: WorldPos) -> Vec3 {
        pos.relative_to(self.origin)
    }
}

#[derive(Clone, Debug, Default)]
struct Slot {
    tile: Option<Arc<NavTile>>,
    generation: u16,
}

/// The tiles in play, with queries across them.
#[derive(Clone, Debug, Default)]
pub struct NavMesh {
    slots: Vec<Slot>,
}

impl NavMesh {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_tile(&mut self, tile: Arc<NavTile>) -> Result<(), NavError> {
        if self.tile(tile.key()).is_some() {
            return Err(NavError::DuplicateTile(tile.key()));
        }
        if let Some(slot) = self.slots.iter_mut().find(|s| s.tile.is_none()) {
            slot.generation = slot.generation.wrapping_add(1);
            slot.tile = Some(tile);
            return Ok(());
        }
        if self.slots.len() >= 1 << 24 {
            return Err(NavError::TooLarge("2^24 tiles".into()));
        }
        self.slots.push(Slot {
            tile: Some(tile),
            generation: 1,
        });
        Ok(())
    }

    pub fn remove_tile(&mut self, key: NavTileKey) -> Result<(), NavError> {
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.tile.as_ref().is_some_and(|t| t.key() == key))
            .ok_or(NavError::UnknownTile(key))?;
        slot.tile = None;
        Ok(())
    }

    pub fn tile(&self, key: NavTileKey) -> Option<&NavTile> {
        self.slots
            .iter()
            .filter_map(|s| s.tile.as_deref())
            .find(|t| t.key() == key)
    }

    pub fn tiles(&self) -> impl Iterator<Item = &NavTile> {
        self.slots.iter().filter_map(|s| s.tile.as_deref())
    }

    fn tiles_in(&self, layer: NavLayer) -> impl Iterator<Item = (u32, u16, &NavTile)> {
        self.slots.iter().enumerate().filter_map(move |(i, s)| {
            s.tile
                .as_deref()
                .filter(|t| t.key().layer == layer)
                .map(|t| (i as u32, s.generation, t))
        })
    }

    pub(crate) fn resolve(&self, poly: PolyRef) -> Option<(&NavTile, &NavPoly)> {
        let slot = self.slots.get(poly.tile_slot() as usize)?;
        if slot.generation != poly.generation() {
            return None;
        }
        let tile = slot.tile.as_deref()?;
        if tile.key().layer != poly.layer() {
            return None;
        }
        Some((tile, tile.polys.get(usize::from(poly.poly()))?))
    }

    /// False when the polygons are in different connected components or either is stale.
    pub fn may_reach(&self, a: PolyRef, b: PolyRef) -> bool {
        if a.tile_slot() != b.tile_slot() {
            return false;
        }
        match (self.resolve(a), self.resolve(b)) {
            (Some((tile, _)), Some(_)) => {
                tile.components[usize::from(a.poly())] == tile.components[usize::from(b.poly())]
            }
            _ => false,
        }
    }

    pub fn area_at(&self, poly: PolyRef) -> AreaId {
        self.resolve(poly).map_or(AreaId::NULL, |(_, p)| p.area)
    }

    /// Saves every tile as `.mnav` bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let tiles: Vec<&NavTile> = self.tiles().collect();
        format::write_mesh(&tiles)
    }

    /// Loads `.mnav` bytes. Refuses bad magic, newer versions and inconsistent data.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NavError> {
        let mut mesh = Self::new();
        for tile in format::read_mesh(bytes)? {
            mesh.add_tile(Arc::new(tile))?;
        }
        Ok(mesh)
    }

    pub fn save(&self, path: &std::path::Path) -> Result<(), NavError> {
        std::fs::write(path, self.to_bytes()).map_err(|e| NavError::Io(e.to_string()))
    }

    pub fn load(path: &std::path::Path) -> Result<Self, NavError> {
        let bytes = std::fs::read(path).map_err(|e| NavError::Io(e.to_string()))?;
        Self::from_bytes(&bytes)
    }
}

#[derive(Debug, Error, Clone, PartialEq)]
pub enum NavError {
    #[error("no walkable geometry")]
    EmptyGeometry,
    #[error("bad geometry: {0}")]
    BadGeometry(String),
    #[error("bad agent profile: {0}")]
    BadProfile(String),
    #[error("bad build config: {0}")]
    BadConfig(String),
    #[error("too large: {0}")]
    TooLarge(String),
    #[error("tile {0:?} is already loaded")]
    DuplicateTile(NavTileKey),
    #[error("tile {0:?} is not loaded")]
    UnknownTile(NavTileKey),
    #[error("not a .mnav file")]
    BadMagic,
    #[error(".mnav version {0} is newer than this build reads")]
    BadVersion(u16),
    #[error(".mnav data ends early")]
    Truncated,
    #[error("corrupt .mnav: {0}")]
    Corrupt(String),
    #[error("navmesh file: {0}")]
    Io(String),
}

/// Why a path query found nothing.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum PathFailure {
    #[error("no polygon near the start")]
    NoStartPoly,
    #[error("no polygon near the goal")]
    NoGoalPoly,
    #[error("the goal cannot be reached")]
    Unreachable,
    #[error("the search ran out of budget")]
    BudgetExceeded,
    #[error("a tile on the way is not loaded")]
    TileUnloaded,
}

#[cfg(test)]
mod tests;
