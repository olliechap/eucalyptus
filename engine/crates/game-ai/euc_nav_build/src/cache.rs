//! The tile cache: each tile's compact heightfield is kept after voxelising, so temporary
//! obstacles carve tiles by re-running regions, contours, polygons and detail only.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_math::WorldPos;
use euc_nav::{AgentProfile, NavError, NavLink, NavMesh, NavTileKey};

use crate::raster::{self, Compact};
use crate::{
    build_tile, prepare, tile_place, voxelise, BakeStats, BakedLevel, NavBuildConfig, NavInput,
    Obstacle,
};

/// Handle of a carved obstacle.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct ObstacleId(pub u32);

#[derive(Clone, Debug)]
struct CachedTile {
    grid: Compact,
    key: NavTileKey,
    origin: WorldPos,
    links: Vec<NavLink>,
}

/// Cached heightfields for a level and the obstacles carved into them.
#[derive(Clone, Debug)]
pub struct TileCache {
    profile: AgentProfile,
    config: NavBuildConfig,
    tiles: BTreeMap<(i32, i32), CachedTile>,
    obstacles: BTreeMap<ObstacleId, Obstacle>,
    next: u32,
    dirty: BTreeSet<(i32, i32)>,
}

impl TileCache {
    /// Voxelises every tile of the level once and bakes it. The tiles use the cook
    /// partitioning; later rebuilds use the runtime one.
    pub fn build(
        input: &NavInput,
        origin: WorldPos,
        profile: &AgentProfile,
        config: &NavBuildConfig,
    ) -> Result<(Self, BakedLevel), NavError> {
        profile.validate()?;
        config.validate()?;
        let prep = prepare(&input.geometry)?;
        let (x0, z0, x1, z1) = prep.tile_range(config.tile_size_m);
        let auto = config.auto_links.any();
        let authored = crate::ladders::authored_links(input, origin, profile);
        let mut cache = Self {
            profile: profile.clone(),
            config: config.clone(),
            tiles: BTreeMap::new(),
            obstacles: BTreeMap::new(),
            next: 0,
            dirty: BTreeSet::new(),
        };
        let mut level = BakedLevel {
            tiles: Vec::new(),
            stats: BakeStats::default(),
        };
        for tz in z0..=z1 {
            for tx in x0..=x1 {
                let Some(grid) = voxelise(&prep, &input.volumes, tx, tz, profile, config) else {
                    continue;
                };
                let (key, tile_origin) = tile_place(origin, tx, tz, profile, config);
                let (tile, auto_links, stats) = build_tile(
                    &grid,
                    key,
                    tile_origin,
                    profile,
                    config,
                    config.partition,
                    &authored,
                    auto,
                )?;
                level.stats.add(&stats);
                let mut links: Vec<NavLink> = tile.links().to_vec();
                links.truncate(links.len() - auto_links.len());
                links.extend(auto_links);
                cache.tiles.insert(
                    (tx, tz),
                    CachedTile {
                        grid,
                        key,
                        origin: tile_origin,
                        links,
                    },
                );
                level.tiles.push(tile);
            }
        }
        if level.tiles.is_empty() {
            return Err(NavError::EmptyGeometry);
        }
        Ok((cache, level))
    }

    /// Tiles in the cache.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Obstacles carved now.
    pub fn obstacles(&self) -> impl Iterator<Item = (ObstacleId, &Obstacle)> {
        self.obstacles.iter().map(|(k, v)| (*k, v))
    }

    /// Tiles waiting for a rebuild.
    pub fn dirty_count(&self) -> usize {
        self.dirty.len()
    }

    fn touched(&self, o: &Obstacle) -> Vec<(i32, i32)> {
        let (lo, hi) = match *o {
            Obstacle::Cylinder { center, radius, .. } => (
                (center.x - radius, center.z - radius),
                (center.x + radius, center.z + radius),
            ),
            Obstacle::Box { min, max } => ((min.x, min.z), (max.x, max.z)),
        };
        let pad = self.profile.radius_m + self.config.voxel_size_m * 2.0;
        let size = self.config.tile_size_m;
        self.tiles
            .keys()
            .filter(|(tx, tz)| {
                let (x0, z0) = (*tx as f32 * size, *tz as f32 * size);
                lo.0 - pad <= x0 + size
                    && hi.0 + pad >= x0
                    && lo.1 - pad <= z0 + size
                    && hi.1 + pad >= z0
            })
            .copied()
            .collect()
    }

    /// Adds an obstacle in level-local metres; the tiles it touches are rebuilt on the next
    /// [`TileCache::update`].
    pub fn add_obstacle(&mut self, obstacle: Obstacle) -> ObstacleId {
        self.next += 1;
        let id = ObstacleId(self.next);
        let touched = self.touched(&obstacle);
        self.dirty.extend(touched);
        self.obstacles.insert(id, obstacle);
        id
    }

    /// Removes an obstacle; its tiles are rebuilt on the next update.
    pub fn remove_obstacle(&mut self, id: ObstacleId) -> Result<(), NavError> {
        let o = self
            .obstacles
            .remove(&id)
            .ok_or_else(|| NavError::BadConfig(format!("no obstacle {}", id.0)))?;
        let touched = self.touched(&o);
        self.dirty.extend(touched);
        Ok(())
    }

    /// Rebuilds up to `max_tiles` dirty tiles in tile order and swaps them into `mesh`.
    /// Returns the keys rebuilt; handles into the old tiles go stale, so corridors through
    /// them re-plan.
    pub fn update(
        &mut self,
        mesh: &mut NavMesh,
        max_tiles: usize,
    ) -> Result<Vec<NavTileKey>, NavError> {
        let todo: Vec<(i32, i32)> = self.dirty.iter().take(max_tiles).copied().collect();
        let mut done = Vec::new();
        for at in todo {
            self.dirty.remove(&at);
            let Some(cached) = self.tiles.get(&at) else {
                continue;
            };
            let mut grid = cached.grid.clone();
            for o in self.obstacles.values() {
                if self.touched(o).contains(&at) {
                    raster::carve(&mut grid, o, self.profile.radius_m, self.profile.height_m);
                }
            }
            let (tile, _, _) = build_tile(
                &grid,
                cached.key,
                cached.origin,
                &self.profile,
                &self.config,
                self.config.runtime_partition,
                &cached.links,
                false,
            )?;
            mesh.replace_tile(Arc::new(tile))?;
            done.push(cached.key);
        }
        Ok(done)
    }
}
