//! The tile cache: each tile's compact heightfield is kept after voxelising, so temporary
//! obstacles and area marks change tiles by re-running regions, contours, polygons and detail
//! only. Dirty tiles are rebuilt in a batch, on jobs when given a job system, and swapped into
//! the mesh together once all of them are built, so queries never see a half-built tile.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_math::{Vec3, WorldPos};
use euc_nav::{AgentProfile, NavError, NavLink, NavMesh, NavSettings, NavTile, NavTileKey};

use crate::raster::{self, Compact};
use crate::{
    authored_in, build_tile, check_obstacles, cut_out, prepare, tile_place, voxelise, AreaVolume,
    BakeStats, BakedLevel, NavBuildConfig, NavInput, Obstacle,
};

/// Handle of a carved obstacle.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct ObstacleId(pub u32);

/// Handle of a runtime area mark.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct AreaMarkId(pub u32);

/// Estimated cost of rebuilding one tile from its cached heightfield, the spec's carve budget.
/// It turns `nav.rebuild_budget_ms` into a tile count, so a rebuild never reads the clock.
pub const TILE_REBUILD_COST_MS: f32 = 1.0;

/// How many dirty tiles one rebuild takes, and which go first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RebuildBudget {
    pub max_tiles: usize,
    /// Level-local points (players, streaming sources) whose nearest dirty tiles go first.
    pub focus: Vec<Vec3>,
}

impl RebuildBudget {
    /// `nav.rebuild_budget_ms` worth of tiles, at least one.
    pub fn from_settings(settings: &NavSettings) -> Self {
        Self {
            max_tiles: ((settings.rebuild_budget_ms / TILE_REBUILD_COST_MS).floor() as usize)
                .max(1),
            focus: Vec::new(),
        }
    }
}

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
    /// The obstacles that reach each tile.
    over: BTreeMap<(i32, i32), BTreeSet<ObstacleId>>,
    /// How many of the first ids are [`NavInput::obstacles`].
    baked: u32,
    marks: BTreeMap<AreaMarkId, AreaVolume>,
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
        check_obstacles(&input.obstacles)?;
        let baked = u32::try_from(input.obstacles.len())
            .map_err(|_| NavError::TooLarge("more obstacles than there are ids".into()))?;
        let (x0, z0, x1, z1) = prep.tile_range(config.tile_size_m);
        let auto = config.auto_links.any();
        let authored = crate::ladders::authored_links(input, origin, profile);
        let mut cache = Self {
            profile: profile.clone(),
            config: config.clone(),
            tiles: BTreeMap::new(),
            obstacles: BTreeMap::new(),
            over: BTreeMap::new(),
            baked,
            marks: BTreeMap::new(),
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
                // The cache keeps the grid from before the carving, so that what falls gives its
                // ground back, also in a tile that has none now.
                let carved = (!input.obstacles.is_empty())
                    .then(|| cut_out(grid.clone(), &input.obstacles, profile, auto));
                let Some(carved) = carved.as_ref().map_or(Some(&grid), Option::as_ref) else {
                    cache.tiles.insert(
                        (tx, tz),
                        CachedTile {
                            grid,
                            key,
                            origin: tile_origin,
                            links: authored_in(&authored, tile_origin, config),
                        },
                    );
                    continue;
                };
                let (tile, auto_links, stats) = build_tile(
                    carved,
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
        for obstacle in &input.obstacles {
            cache.next += 1;
            cache.put(ObstacleId(cache.next), *obstacle);
        }
        Ok((cache, level))
    }

    /// The id of [`NavInput::obstacles`]`[index]`, to take it out when it falls. `None` past the
    /// input's end, or once it was removed. The index counts in the input that was built from:
    /// [`NavInput::gather`] leaves out what is outside its bounds and puts earlier sources first.
    pub fn baked_obstacle(&self, index: usize) -> Option<ObstacleId> {
        let id = u32::try_from(index).ok().filter(|i| *i < self.baked)? + 1;
        (self.obstacles.contains_key(&ObstacleId(id))).then_some(ObstacleId(id))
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
        let (lo, hi) = o.extent();
        self.tiles_over(lo, hi)
    }

    /// Notes an obstacle under every tile it reaches, and gives those tiles.
    fn put(&mut self, id: ObstacleId, obstacle: Obstacle) -> Vec<(i32, i32)> {
        let touched = self.touched(&obstacle);
        for at in &touched {
            self.over.entry(*at).or_default().insert(id);
        }
        self.obstacles.insert(id, obstacle);
        touched
    }

    /// Takes an obstacle out of the cache and from every tile it reached, and gives those tiles.
    fn take(&mut self, id: ObstacleId) -> Result<Vec<(i32, i32)>, NavError> {
        let o = self
            .obstacles
            .remove(&id)
            .ok_or_else(|| NavError::BadConfig(format!("no obstacle {}", id.0)))?;
        let touched = self.touched(&o);
        for at in &touched {
            if let Some(ids) = self.over.get_mut(at) {
                ids.remove(&id);
                if ids.is_empty() {
                    self.over.remove(at);
                }
            }
        }
        Ok(touched)
    }

    fn tiles_over(&self, lo: (f32, f32), hi: (f32, f32)) -> Vec<(i32, i32)> {
        let near = self.profile.radius_m + self.config.voxel_size_m * 2.0;
        let pad = if self.config.auto_links.climbs {
            let cs = self.config.voxel_size_m;
            near.max(crate::border(&self.profile, &self.config, cs) as f32 * cs)
        } else {
            near
        };
        let size = self.config.tile_size_m;
        // The rows from one before to one after what the sizes say, and the exact test on those.
        let first = |v: f32| ((v / size).floor() as i32).saturating_sub(2);
        let last = |v: f32| ((v / size).floor() as i32).saturating_add(2);
        let (z0, z1) = (first(lo.1 - pad), last(hi.1 + pad));
        let (x0, x1) = (first(lo.0 - pad), last(hi.0 + pad));
        if x0 > x1 || z0 > z1 {
            return Vec::new();
        }
        self.tiles
            .range((x0, z0)..=(x1, z1))
            .map(|(at, _)| *at)
            .filter(|(tx, tz)| {
                let (x0, z0) = (*tx as f32 * size, *tz as f32 * size);
                lo.0 - pad <= x0 + size
                    && hi.0 + pad >= x0
                    && lo.1 - pad <= z0 + size
                    && hi.1 + pad >= z0
            })
            .collect()
    }

    /// Adds an obstacle in level-local metres; the tiles it touches are rebuilt on the next
    /// [`TileCache::update`].
    pub fn add_obstacle(&mut self, obstacle: Obstacle) -> ObstacleId {
        self.next += 1;
        let id = ObstacleId(self.next);
        let touched = self.put(id, obstacle);
        self.dirty.extend(touched);
        id
    }

    /// Removes an obstacle; its tiles are rebuilt on the next update.
    pub fn remove_obstacle(&mut self, id: ObstacleId) -> Result<(), NavError> {
        let touched = self.take(id)?;
        self.dirty.extend(touched);
        Ok(())
    }

    /// Moves an obstacle, such as a pushed crate: the tiles it left and the tiles it now
    /// touches are rebuilt on the next update.
    pub fn move_obstacle(&mut self, id: ObstacleId, obstacle: Obstacle) -> Result<(), NavError> {
        let mut touched = self.take(id)?;
        touched.extend(self.put(id, obstacle));
        self.dirty.extend(touched);
        Ok(())
    }

    /// Marks an area on the walkable surface at run time (a fire, a spill, a no-go zone);
    /// [`euc_nav::AreaId::NULL`] cuts it out. Its tiles are rebuilt on the next update.
    pub fn add_area(&mut self, volume: AreaVolume) -> AreaMarkId {
        self.next += 1;
        let id = AreaMarkId(self.next);
        let touched = self.tiles_over((volume.min.x, volume.min.z), (volume.max.x, volume.max.z));
        self.dirty.extend(touched);
        self.marks.insert(id, volume);
        id
    }

    /// Removes an area mark; its tiles are rebuilt on the next update.
    pub fn remove_area(&mut self, id: AreaMarkId) -> Result<(), NavError> {
        let v = self
            .marks
            .remove(&id)
            .ok_or_else(|| NavError::BadConfig(format!("no area mark {}", id.0)))?;
        let touched = self.tiles_over((v.min.x, v.min.z), (v.max.x, v.max.z));
        self.dirty.extend(touched);
        Ok(())
    }

    /// Rebuilds up to `max_tiles` dirty tiles in tile order and swaps them into `mesh`.
    /// Returns the keys rebuilt; handles into the old tiles go stale, so corridors through
    /// them repair or re-plan.
    pub fn update(
        &mut self,
        mesh: &mut NavMesh,
        max_tiles: usize,
    ) -> Result<Vec<NavTileKey>, NavError> {
        self.rebuild(
            mesh,
            &RebuildBudget {
                max_tiles,
                focus: Vec::new(),
            },
            None,
        )
    }

    /// Rebuilds the budget's worth of dirty tiles, those nearest a focus point first (then in
    /// tile order), on `jobs` when given, and swaps them all into `mesh` once every one is
    /// built. On an error nothing is swapped and the tiles stay dirty.
    pub fn rebuild(
        &mut self,
        mesh: &mut NavMesh,
        budget: &RebuildBudget,
        jobs: Option<&JobSystem>,
    ) -> Result<Vec<NavTileKey>, NavError> {
        let size = self.config.tile_size_m;
        let near = |at: &(i32, i32)| {
            let c = Vec3::new((at.0 as f32 + 0.5) * size, 0.0, (at.1 as f32 + 0.5) * size);
            budget
                .focus
                .iter()
                .map(|f| (f.x - c.x) * (f.x - c.x) + (f.z - c.z) * (f.z - c.z))
                .fold(f32::INFINITY, f32::min)
        };
        let mut todo: Vec<(i32, i32)> = self.dirty.iter().copied().collect();
        todo.sort_by(|a, b| near(a).total_cmp(&near(b)).then(a.cmp(b)));
        todo.truncate(budget.max_tiles);
        let mut work = Vec::with_capacity(todo.len());
        for at in &todo {
            let Some(cached) = self.tiles.get(at) else {
                continue;
            };
            let mut grid = cached.grid.clone();
            for id in self.over.get(at).into_iter().flatten() {
                if let Some(o) = self.obstacles.get(id) {
                    raster::carve(&mut grid, o, self.profile.radius_m, self.profile.height_m);
                }
            }
            let marks: Vec<AreaVolume> = self.marks.values().copied().collect();
            raster::mark_volumes(&mut grid, &marks);
            work.push((grid, cached.key, cached.origin, cached.links.clone()));
        }
        let shared = Arc::new((self.profile.clone(), self.config.clone()));
        let build = move |part: Vec<(Compact, NavTileKey, WorldPos, Vec<NavLink>)>| {
            part.into_iter()
                .map(|(grid, key, origin, links)| {
                    let (profile, config) = &*shared;
                    build_tile(
                        &grid,
                        key,
                        origin,
                        profile,
                        config,
                        config.runtime_partition,
                        &links,
                        false,
                    )
                    .map(|(tile, _, _)| tile)
                })
                .collect::<Vec<Result<NavTile, NavError>>>()
        };
        let built = match jobs {
            Some(jobs) => jobs.for_each_chunk(work, 1, false, build),
            None => build(work),
        };
        let tiles = built
            .into_iter()
            .collect::<Result<Vec<NavTile>, NavError>>()?;
        let mut done = Vec::with_capacity(tiles.len());
        for (at, tile) in todo.iter().zip(tiles) {
            self.dirty.remove(at);
            done.push(tile.key());
            mesh.replace_tile(Arc::new(tile))?;
        }
        Ok(done)
    }
}
