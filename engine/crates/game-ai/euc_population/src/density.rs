//! The density field: a target count of pedestrians and vehicles for every spawn tile around a
//! set of sources (module spec, What to build 3; "Density and spawning").

use euc_ecs::{Resource, World};
use euc_math::{DVec3, WorldPos};
use euc_weather::{WeatherGrid, WeatherKind, WeatherState, WorldClock};

use crate::{CapacityMap, DensityKind, DistrictMap, PopulationTables, SpawnTile};

/// The largest radius a [`DensitySource`] reaches; larger radii are clamped to it. Four times
/// the spec's 400 m keeps a bad value from walking millions of tiles.
pub const MAX_SOURCE_RADIUS_M: f64 = 4096.0;

/// What the field is evaluated at: the hour and weekday of the world clock, the weather kind,
/// and one scale for everything else.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensityInputs {
    /// Hour of the day, `[0, 24)`; other values wrap.
    pub hour: f32,
    /// Day of the week, `0..=6`; other values wrap. Day 0 of the world clock is weekday 0.
    pub weekday: u8,
    pub weather: WeatherKind,
    /// Multiplies every target: `pop.density_scale` times the spawn budget's dynamic scale and,
    /// until dispatch (POP-07) and overrides (POP-08) add per-tile terms, wanted and event
    /// scales. Not finite or negative reads as 0.
    pub scale: f32,
}

impl DensityInputs {
    /// The inputs at `clock`'s hour and weekday, under `weather`.
    pub fn from_clock(clock: &WorldClock, weather: &WeatherState, scale: f32) -> Self {
        Self {
            hour: clock.hour(),
            weekday: (clock.day() % 7) as u8,
            weather: weather.kind,
            scale,
        }
    }

    /// The inputs of `world` at `pos`: its clock's hour and weekday and its weather there; noon,
    /// weekday 0 and clear for what it does not have.
    pub fn of_world(world: &World, pos: WorldPos, scale: f32) -> Self {
        let clock = world.resource::<WorldClock>();
        let weather = world.resource::<WeatherGrid>();
        Self {
            hour: clock.map_or(12.0, WorldClock::hour),
            weekday: clock.map_or(0, |c| (c.day() % 7) as u8),
            weather: weather.map_or(WeatherKind::Clear, |grid| grid.sample(pos).kind),
            scale,
        }
    }

    fn clean_scale(&self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            0.0
        }
    }
}

/// A place the field is evaluated around: a streaming source, or a cluster of players on a
/// server (POP-D7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensitySource {
    pub pos: WorldPos,
    /// Tiles whose centres lie within this ground-plane distance are evaluated. The module
    /// spec's 400 m is `pop.tier_distances_m.minimal`.
    pub radius_m: f64,
}

/// One tile's target: how many agents it should hold now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileTarget {
    pub tile: SpawnTile,
    pub pedestrians: f32,
    pub vehicles: f32,
}

/// What the last update did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DensityStats {
    /// Tiles evaluated.
    pub tiles: u32,
    /// District samples taken (four a tile with capacity).
    pub samples: u32,
    /// Samples in a district the tables do not know; they add 0.
    pub unknown_district_samples: u32,
    /// Sum of every tile's pedestrian target.
    pub pedestrians: f32,
    /// Sum of every tile's vehicle target.
    pub vehicles: f32,
}

/// Target densities for the tiles around the current sources, in [`SpawnTile`] order. Reused
/// from update to update: once its vectors have grown, an update allocates nothing. An ECS
/// resource.
#[derive(Clone, Debug, Default)]
pub struct DensityField {
    targets: Vec<TileTarget>,
    tiles: Vec<SpawnTile>,
    /// Per district in table order: (pedestrians, vehicles) per unit at this update's inputs.
    district_density: Vec<(f32, f32)>,
    stats: DensityStats,
}

impl Resource for DensityField {}

impl DensityField {
    pub fn new() -> Self {
        Self::default()
    }

    /// Re-evaluates the field: every tile whose centre lies within some source's radius, once,
    /// in tile order. A source with a position or radius that is not finite adds nothing.
    pub fn update(
        &mut self,
        sources: &[DensitySource],
        inputs: &DensityInputs,
        tables: &PopulationTables,
        map: &DistrictMap,
        capacity: &CapacityMap,
    ) {
        let grid = map.grid();
        self.tiles.clear();
        for source in sources {
            collect_tiles(source, grid, &mut self.tiles);
        }
        self.tiles.sort_unstable();
        self.tiles.dedup();

        self.district_density.clear();
        for (index, rules) in tables.districts().iter().enumerate() {
            let profile = tables.profile_at(index);
            self.district_density.push((
                profile.density(DensityKind::Pedestrians, inputs) * rules.density_scale,
                profile.density(DensityKind::Vehicles, inputs) * rules.density_scale,
            ));
        }

        self.targets.clear();
        let mut stats = DensityStats::default();
        let densities = &self.district_density;
        for &tile in &self.tiles {
            let target = evaluate(tile, inputs, map, capacity, &mut stats, |district| {
                tables.district_index(district).map(|i| densities[i])
            });
            stats.pedestrians += target.pedestrians;
            stats.vehicles += target.vehicles;
            self.targets.push(target);
        }
        stats.tiles = self.targets.len() as u32;
        self.stats = stats;
    }

    /// Every evaluated tile's target, in tile order.
    pub fn targets(&self) -> &[TileTarget] {
        &self.targets
    }

    /// `tile`'s target, if the last update evaluated it.
    pub fn target(&self, tile: SpawnTile) -> Option<&TileTarget> {
        self.targets
            .binary_search_by_key(&tile, |t| t.tile)
            .ok()
            .map(|i| &self.targets[i])
    }

    pub fn stats(&self) -> DensityStats {
        self.stats
    }
}

/// One tile's target, computed directly: the value [`DensityField::update`] gives the tile.
pub fn tile_target(
    tile: SpawnTile,
    inputs: &DensityInputs,
    tables: &PopulationTables,
    map: &DistrictMap,
    capacity: &CapacityMap,
) -> TileTarget {
    let mut stats = DensityStats::default();
    evaluate(tile, inputs, map, capacity, &mut stats, |district| {
        let index = tables.district_index(district)?;
        let rules = &tables.districts()[index];
        let profile = tables.profile_at(index);
        Some((
            profile.density(DensityKind::Pedestrians, inputs) * rules.density_scale,
            profile.density(DensityKind::Vehicles, inputs) * rules.density_scale,
        ))
    })
}

/// Pushes the tiles whose centres lie within `source`'s radius, row by row.
fn collect_tiles(source: &DensitySource, grid: &euc_world::GridDesc, out: &mut Vec<SpawnTile>) {
    let p = source.pos.0;
    if !(p.x.is_finite() && p.z.is_finite() && source.radius_m.is_finite()) {
        return;
    }
    let r = source.radius_m.clamp(0.0, MAX_SOURCE_RADIUS_M);
    let corner = |dx: f64, dz: f64| WorldPos(DVec3::new(p.x + dx, 0.0, p.z + dz));
    let lo = SpawnTile::from_world(corner(-r, -r), grid);
    let hi = SpawnTile::from_world(corner(r, r), grid);
    let r2 = r * r;
    for z in lo.z..=hi.z {
        for x in lo.x..=hi.x {
            let tile = SpawnTile { z, x };
            let c = tile.center(grid).0;
            let (dx, dz) = (c.x - p.x, c.z - p.z);
            if dx * dx + dz * dz <= r2 {
                out.push(tile);
            }
        }
    }
}

/// The mean density over the tile's four sub-squares (one district sample each, at the centre
/// of a 16 m sub-square on the default grid), times its capacity and the input scale.
fn evaluate(
    tile: SpawnTile,
    inputs: &DensityInputs,
    map: &DistrictMap,
    capacity: &CapacityMap,
    stats: &mut DensityStats,
    density_of: impl Fn(crate::DistrictId) -> Option<(f32, f32)>,
) -> TileTarget {
    let cap = capacity.tile(tile);
    let mut target = TileTarget {
        tile,
        pedestrians: 0.0,
        vehicles: 0.0,
    };
    if cap.sidewalk_m2 <= 0.0 && cap.lane_m <= 0.0 {
        return target;
    }
    let grid = map.grid();
    let quarter = SpawnTile::size_m(grid) / 4.0;
    let c = tile.center(grid).0;
    let (mut ped, mut veh) = (0.0f32, 0.0f32);
    for (dx, dz) in [
        (-quarter, -quarter),
        (quarter, -quarter),
        (-quarter, quarter),
        (quarter, quarter),
    ] {
        let district = map.district_at(WorldPos(DVec3::new(c.x + dx, 0.0, c.z + dz)));
        stats.samples += 1;
        match density_of(district) {
            Some((p, v)) => {
                ped += p;
                veh += v;
            }
            None => stats.unknown_district_samples += 1,
        }
    }
    let scale = inputs.clean_scale();
    target.pedestrians = ped / 4.0 * (cap.sidewalk_m2 / 1000.0) * scale;
    target.vehicles = veh / 4.0 * (cap.lane_m / 1000.0) * scale;
    target
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_read_hour_and_weekday_from_the_clock() {
        let rain = WeatherState::of_kind(WeatherKind::Rain, 0.7, 10.0, 0.6);
        // Day 9 of year 0 at 07:30: weekday 2.
        let clock = WorldClock::at(0, 10, 7.5);
        let inputs = DensityInputs::from_clock(&clock, &rain, 0.8);
        assert_eq!(inputs.hour, 7.5);
        assert_eq!(inputs.weekday, 2);
        assert_eq!(inputs.weather, WeatherKind::Rain);
        assert_eq!(inputs.scale, 0.8);
        // A year has 365 days, so weekdays carry across years: day 365 is weekday 1.
        let next_year = WorldClock::at(1, 1, 0.0);
        assert_eq!(DensityInputs::from_clock(&next_year, &rain, 1.0).weekday, 1);
        for bad in [f32::NAN, f32::NEG_INFINITY, -1.0] {
            let inputs = DensityInputs {
                scale: bad,
                ..inputs
            };
            assert_eq!(inputs.clean_scale(), 0.0);
        }
    }
}
