//! The population cell payload kinds (POP-10): a leaf cell's cooked districts go into the
//! world's [`DistrictMap`] and its spawn capacity into the [`CapacityMap`] when the cell
//! activates, and leave when it goes. A data layer's payload for a cell stands in for the
//! cell's own while the layer is on.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::World;
use euc_world::{CellId, CellPayloadKind, DataLayerId, GridDesc, WorldError};

use crate::{
    CapacityCellData, CapacityMap, DistrictCellData, DistrictId, DistrictMap, PopulationError,
    TileCapacity,
};

/// The payload kind of a leaf cell's cooked districts (`.mdist`).
pub const DISTRICT_KIND: &str = "district";
/// The payload kind of a leaf cell's cooked spawn capacity (`.mpopcap`).
pub const CAPACITY_KIND: &str = "spawn_capacity";

/// One payload: a cell's own, or one data layer's.
#[derive(Debug)]
struct Staged<T> {
    layer: Option<DataLayerId>,
    data: Arc<T>,
    active: bool,
}

/// What a kind has loaded for each cell, which payload wins, and which one is in the world.
#[derive(Debug)]
struct LayeredCells<T> {
    staged: BTreeMap<CellId, Vec<Staged<T>>>,
    applied: BTreeMap<CellId, Arc<T>>,
    priorities: BTreeMap<DataLayerId, i16>,
}

impl<T> Default for LayeredCells<T> {
    fn default() -> Self {
        Self {
            staged: BTreeMap::new(),
            applied: BTreeMap::new(),
            priorities: BTreeMap::new(),
        }
    }
}

/// What the world should change for a cell.
enum Change<T> {
    None,
    Set(Arc<T>),
    Clear,
}

impl<T> LayeredCells<T> {
    /// Any layer wins over the cell's own payload, then the greater priority, then the
    /// greater id: `NavTileKind`'s ranking.
    fn rank(&self, layer: Option<DataLayerId>) -> (bool, i16, u32) {
        match layer {
            None => (false, 0, 0),
            Some(layer) => (
                true,
                self.priorities.get(&layer).copied().unwrap_or(0),
                layer.0,
            ),
        }
    }

    fn stage(&mut self, cell: CellId, layer: Option<DataLayerId>, data: T) {
        let staged = self.staged.entry(cell).or_default();
        // A payload loaded again for the same layer takes the place of the first, and keeps
        // its place in the world until the next change.
        let active = staged
            .iter()
            .find(|s| s.layer == layer)
            .is_some_and(|s| s.active);
        staged.retain(|s| s.layer != layer);
        staged.push(Staged {
            layer,
            data: Arc::new(data),
            active,
        });
    }

    fn set_active(&mut self, cell: CellId, layer: Option<Option<DataLayerId>>, active: bool) {
        if let Some(staged) = self.staged.get_mut(&cell) {
            for s in staged {
                if layer.is_none_or(|layer| s.layer == layer) {
                    s.active = active;
                }
            }
        }
    }

    fn unload(&mut self, cell: CellId, layer: Option<DataLayerId>) {
        match layer {
            None => {
                self.staged.remove(&cell);
            }
            Some(layer) => {
                if let Some(staged) = self.staged.get_mut(&cell) {
                    staged.retain(|s| s.layer != Some(layer));
                    if staged.is_empty() {
                        self.staged.remove(&cell);
                    }
                }
            }
        }
    }

    /// The change that brings the world to the winning active payload of `cell`.
    fn change(&self, cell: CellId) -> Change<T> {
        let wanted = self.staged.get(&cell).and_then(|staged| {
            staged
                .iter()
                .filter(|s| s.active)
                .max_by_key(|s| self.rank(s.layer))
        });
        match (wanted, self.applied.get(&cell)) {
            (Some(want), Some(have)) if Arc::ptr_eq(&want.data, have) => Change::None,
            (Some(want), _) => Change::Set(want.data.clone()),
            (None, Some(_)) => Change::Clear,
            (None, None) => Change::None,
        }
    }

    /// Records what the world now has for `cell`.
    fn record(&mut self, cell: CellId, now: Option<Arc<T>>) {
        match now {
            Some(data) => self.applied.insert(cell, data),
            None => self.applied.remove(&cell),
        };
    }
}

/// The `"district"` payload kind: cooked [`DistrictCellData`] whose raster and polygons are in
/// the world's [`DistrictMap`] while their cell is active. Servers load it: spawning runs on
/// the server.
///
/// A data layer's payload for a cell replaces the cell's whole raster and cooked polygons
/// while the layer is on (a mission repaints a block), and the cell's own come back when it
/// goes off.
#[derive(Debug)]
pub struct DistrictCellKind {
    grid: GridDesc,
    fallback: DistrictId,
    cells: LayeredCells<DistrictCellData>,
    refused: u64,
}

impl DistrictCellKind {
    /// The kind for a world on `grid`. It makes the world's [`DistrictMap`], reading
    /// `fallback` where nothing is painted, unless the world has one on the same grid.
    pub fn new(grid: GridDesc, fallback: DistrictId) -> DistrictCellKind {
        DistrictCellKind {
            grid,
            fallback,
            cells: LayeredCells::default(),
            refused: 0,
        }
    }

    /// Sets a data layer's priority, as the world's manifest gives it. Where two layers carry
    /// a payload for one cell, the greater priority wins, then the greater id; any layer wins
    /// over the cell's own. Layers never set have priority 0.
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16) {
        self.cells.priorities.insert(layer, priority);
    }

    /// Cells with a decoded payload, in the map or waiting for their cell to activate.
    pub fn staged_cells(&self) -> usize {
        self.cells.staged.len()
    }

    /// Payloads the map could not take: the world's map is on another grid. 0 when healthy.
    pub fn refused(&self) -> u64 {
        self.refused
    }

    fn apply(&mut self, cell: CellId, world: &mut World) {
        let change = self.cells.change(cell);
        if matches!(change, Change::None) {
            return;
        }
        if world.resource::<DistrictMap>().is_none() {
            world.insert_resource(DistrictMap::new(self.grid, self.fallback));
        }
        let Some(map) = world.resource_mut::<DistrictMap>() else {
            return;
        };
        if *map.grid() != self.grid {
            self.refused += 1;
            return;
        }
        match change {
            Change::None => {}
            Change::Set(data) => {
                // The payload was checked on load, so neither call can refuse it.
                let set = map
                    .set_raster(cell, data.raster.clone())
                    .and_then(|()| map.set_cell_polygons(cell, data.polygons.clone()));
                if set.is_ok() {
                    self.cells.record(cell, Some(data));
                } else {
                    map.remove_raster(cell);
                    map.remove_cell_polygons(cell);
                    self.cells.record(cell, None);
                    self.refused += 1;
                }
            }
            Change::Clear => {
                map.remove_raster(cell);
                map.remove_cell_polygons(cell);
                self.cells.record(cell, None);
            }
        }
    }
}

impl CellPayloadKind for DistrictCellKind {
    fn name(&self) -> &'static str {
        DISTRICT_KIND
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let refuse = |reason: String| WorldError::PayloadDecode {
            cell,
            kind: DISTRICT_KIND,
            reason,
        };
        let data = DistrictCellData::decode(bytes).map_err(|err| refuse(err.to_string()))?;
        if data.cell != cell {
            return Err(refuse("the districts are for another cell".into()));
        }
        // What the map would refuse fails the cell now, not when it activates.
        let mut check = DistrictMap::new(self.grid, self.fallback);
        check
            .set_raster(cell, data.raster.clone())
            .and_then(|()| check.set_cell_polygons(cell, data.polygons.clone()))
            .map_err(|err: PopulationError| refuse(err.to_string()))?;
        self.cells.stage(cell, layer, data);
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        self.cells.set_active(cell, None, true);
        self.apply(cell, world);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        self.cells.set_active(cell, None, false);
        self.apply(cell, world);
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        self.cells.unload(cell, None);
        self.apply(cell, world);
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.cells.set_active(cell, Some(Some(layer)), true);
        self.apply(cell, world);
    }

    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.cells.set_active(cell, Some(Some(layer)), false);
        self.apply(cell, world);
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.cells.unload(cell, Some(layer));
        self.apply(cell, world);
    }
}

/// The `"spawn_capacity"` payload kind: cooked [`CapacityCellData`] whose tiles are in the
/// world's [`CapacityMap`] while their cell is active. Servers load it.
///
/// A data layer's payload for a cell replaces the cell's whole capacity while the layer is on
/// (a closed street holds no traffic), and the cell's own comes back when it goes off.
#[derive(Debug)]
pub struct CapacityCellKind {
    grid: GridDesc,
    default: TileCapacity,
    cells: LayeredCells<CapacityCellData>,
    refused: u64,
}

impl CapacityCellKind {
    /// The kind for a world on `grid`. It makes the world's [`CapacityMap`], whose tiles
    /// without data read `default`, unless the world has one on the same grid. Refuses a
    /// default a tile cannot hold.
    pub fn new(grid: GridDesc, default: TileCapacity) -> Result<CapacityCellKind, PopulationError> {
        CapacityMap::new(grid, default)?;
        Ok(CapacityCellKind {
            grid,
            default,
            cells: LayeredCells::default(),
            refused: 0,
        })
    }

    /// As [`DistrictCellKind::set_layer_priority`].
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16) {
        self.cells.priorities.insert(layer, priority);
    }

    /// Cells with a decoded payload, in the map or waiting for their cell to activate.
    pub fn staged_cells(&self) -> usize {
        self.cells.staged.len()
    }

    /// Payloads the map could not take: the world's map is on another grid. 0 when healthy.
    pub fn refused(&self) -> u64 {
        self.refused
    }

    fn apply(&mut self, cell: CellId, world: &mut World) {
        let change = self.cells.change(cell);
        if matches!(change, Change::None) {
            return;
        }
        if world.resource::<CapacityMap>().is_none() {
            let Ok(map) = CapacityMap::new(self.grid, self.default) else {
                return;
            };
            world.insert_resource(map);
        }
        let Some(map) = world.resource_mut::<CapacityMap>() else {
            return;
        };
        if *map.grid() != self.grid {
            self.refused += 1;
            return;
        }
        match change {
            Change::None => {}
            Change::Set(data) => {
                if map.set_cell(cell, data.capacity.clone()).is_ok() {
                    self.cells.record(cell, Some(data));
                } else {
                    map.remove_cell(cell);
                    self.cells.record(cell, None);
                    self.refused += 1;
                }
            }
            Change::Clear => {
                map.remove_cell(cell);
                self.cells.record(cell, None);
            }
        }
    }
}

impl CellPayloadKind for CapacityCellKind {
    fn name(&self) -> &'static str {
        CAPACITY_KIND
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let refuse = |reason: String| WorldError::PayloadDecode {
            cell,
            kind: CAPACITY_KIND,
            reason,
        };
        let data = CapacityCellData::decode(bytes).map_err(|err| refuse(err.to_string()))?;
        if data.cell != cell {
            return Err(refuse("the capacity is for another cell".into()));
        }
        let mut check = CapacityMap::new(self.grid, self.default)
            .map_err(|err: PopulationError| refuse(err.to_string()))?;
        check
            .set_cell(cell, data.capacity.clone())
            .map_err(|err| refuse(err.to_string()))?;
        self.cells.stage(cell, layer, data);
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        self.cells.set_active(cell, None, true);
        self.apply(cell, world);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        self.cells.set_active(cell, None, false);
        self.apply(cell, world);
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        self.cells.unload(cell, None);
        self.apply(cell, world);
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.cells.set_active(cell, Some(Some(layer)), true);
        self.apply(cell, world);
    }

    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.cells.set_active(cell, Some(Some(layer)), false);
        self.apply(cell, world);
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.cells.unload(cell, Some(layer));
        self.apply(cell, world);
    }
}
