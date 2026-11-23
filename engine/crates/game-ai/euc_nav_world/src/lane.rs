//! The `"lane"` payload kind (NAV-16): a cell's `.mlane` chunk enters the world's lane graph
//! when the cell activates and leaves when it goes, and a data layer's chunk stands in for
//! the base chunk while the layer is on.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Resource, World};
use euc_math::{DVec3, WorldPos};
use euc_nav::{LaneChunk, LaneChunkKey, LaneGraph, LaneSettings, NavError};
use euc_world::{Activation, CellId, CellPayloadKind, DataLayerId, GridDesc, WorldError};

/// The payload kind of a leaf cell's lane chunk.
pub const LANE_KIND: &str = "lane";

/// How a world's leaf cells name their lane chunks.
///
/// A cell's chunk key is the cell's bits, and its chunk is cooked from the cell's minimum
/// corner, so lane points stay in small `f32` metres anywhere in the world. Only leaf cells
/// of slab 0 carry lanes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LaneCellLayout {
    grid: GridDesc,
}

impl LaneCellLayout {
    /// The layout of `grid`, which must be a valid grid.
    pub fn new(grid: GridDesc) -> Result<LaneCellLayout, NavError> {
        grid.validate()
            .map_err(|err| NavError::BadConfig(format!("the lane layout's grid: {err}")))?;
        Ok(LaneCellLayout { grid })
    }

    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// Whether `cell` can carry lanes: a leaf cell of slab 0 inside the grid.
    pub fn holds(&self, cell: CellId) -> bool {
        cell.level() == 0 && cell.slab() == 0 && self.grid.contains_cell(cell)
    }

    /// The chunk key of a cell: its bits.
    pub fn chunk_key(&self, cell: CellId) -> LaneChunkKey {
        LaneChunkKey(cell.to_bits())
    }

    /// The leaf cell of slab 0 that a chunk key names, if the grid has it.
    pub fn cell_of(&self, key: LaneChunkKey) -> Option<CellId> {
        let cell = CellId::from_bits(key.0);
        self.holds(cell).then_some(cell)
    }

    /// The cell's minimum corner at height 0: the origin its chunk is cooked from.
    pub fn cell_origin(&self, cell: CellId) -> WorldPos {
        let min = cell.bounds(&self.grid).min;
        WorldPos(DVec3::new(min.0.x, 0.0, min.0.z))
    }

    /// The cells whose road data the cook of `cell` reads besides the cell's own: the leaf
    /// cells of slab 0 around it that the grid has (up to eight), ascending. A junction's
    /// curves may join lanes in them (`euc_nav_build::cook_lane_cell`).
    pub fn cells_around(&self, cell: CellId) -> Vec<CellId> {
        let mut around = Vec::with_capacity(8);
        let (x, y) = (i64::from(cell.x()), i64::from(cell.y()));
        for dy in -1..=1i64 {
            for dx in -1..=1i64 {
                if (dx, dy) == (0, 0) || x + dx < 0 || y + dy < 0 {
                    continue;
                }
                let Some(near) = CellId::new(0, (x + dx) as u32, (y + dy) as u32, 0) else {
                    continue;
                };
                if self.grid.contains_cell(near) {
                    around.push(near);
                }
            }
        }
        around.sort_unstable();
        around
    }
}

/// The world's lane graph while it streams, and whose chunk each cell has in it.
///
/// [`LaneChunkKind`] makes it with the first chunk. Routing reads [`Self::graph`]; population
/// writes signal states and congestion through [`Self::graph_mut`]. Lane ids of a cell that
/// left stop resolving, and routes through them should be planned again.
#[derive(Debug)]
pub struct StreamedLaneGraph {
    graph: LaneGraph,
    /// Per cell with a chunk in the graph: the chunk, and the layer it came from.
    cells: BTreeMap<CellId, (Option<DataLayerId>, Arc<LaneChunk>)>,
    refused_chunks: u64,
}

impl Resource for StreamedLaneGraph {}

impl StreamedLaneGraph {
    fn new(settings: LaneSettings) -> StreamedLaneGraph {
        StreamedLaneGraph {
            graph: LaneGraph::new(settings),
            cells: BTreeMap::new(),
            refused_chunks: 0,
        }
    }

    pub fn graph(&self) -> &LaneGraph {
        &self.graph
    }

    /// The graph, for signal states and congestion. Chunks of streamed cells are the kind's:
    /// one inserted or removed here is put right at its cell's next change.
    pub fn graph_mut(&mut self) -> &mut LaneGraph {
        &mut self.graph
    }

    /// The cells with a chunk in the graph, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.cells.keys().copied()
    }

    /// Which chunk `cell` has in the graph: `Some(None)` its base chunk, `Some(Some(layer))`
    /// a data layer's, `None` none.
    pub fn cell_chunk(&self, cell: CellId) -> Option<Option<DataLayerId>> {
        self.cells.get(&cell).map(|(layer, _)| *layer)
    }

    /// Chunks the graph refused (one of their lanes was already loaded from another cell's
    /// chunk). 0 in a healthy world.
    pub fn refused_chunks(&self) -> u64 {
        self.refused_chunks
    }
}

/// One payload's chunk: a cell's base chunk, or one data layer's.
#[derive(Debug)]
struct Staged {
    layer: Option<DataLayerId>,
    chunk: Arc<LaneChunk>,
    /// Whether the chunk may be in the graph.
    active: bool,
}

/// The `"lane"` payload kind: cooked `.mlane` chunks whose lanes are in the world's
/// [`StreamedLaneGraph`] while their cell is active. Servers load it: traffic runs on the
/// server.
///
/// A cell can have a chunk in several data layers. A layer's chunk replaces the cell's whole
/// chunk while the layer is on (a road closure is the cell cooked without the closed lanes),
/// and the chunk it replaced comes back when it goes off.
#[derive(Debug)]
pub struct LaneChunkKind {
    layout: LaneCellLayout,
    settings: LaneSettings,
    cells: BTreeMap<CellId, Vec<Staged>>,
    priorities: BTreeMap<DataLayerId, i16>,
}

impl LaneChunkKind {
    /// The kind for a world laid out as `layout`, whose lane graph uses `settings`
    /// (`LaneSettings::from_values`).
    pub fn new(layout: LaneCellLayout, settings: LaneSettings) -> LaneChunkKind {
        LaneChunkKind {
            layout,
            settings,
            cells: BTreeMap::new(),
            priorities: BTreeMap::new(),
        }
    }

    pub fn layout(&self) -> &LaneCellLayout {
        &self.layout
    }

    /// Sets a data layer's priority, as the world's manifest gives it. Where two layers carry
    /// a chunk for one cell, the greater priority wins, then the greater id; any layer wins
    /// over the base chunk. Layers never set have priority 0.
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16) {
        self.priorities.insert(layer, priority);
    }

    /// Cells with a decoded chunk, in the graph or waiting for their cell to activate.
    pub fn staged_cells(&self) -> usize {
        self.cells.len()
    }

    /// Where a chunk stands against the others of its cell: greater wins.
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

    /// The chunk `cell` should have in the graph: the active one of greatest rank.
    fn wanted(&self, cell: CellId) -> Option<(Option<DataLayerId>, Arc<LaneChunk>)> {
        self.cells
            .get(&cell)?
            .iter()
            .filter(|staged| staged.active)
            .max_by_key(|staged| self.rank(staged.layer))
            .map(|staged| (staged.layer, staged.chunk.clone()))
    }

    /// Brings the graph to what `cell` should have in it.
    fn apply(&self, cell: CellId, world: &mut World) {
        let wanted = self.wanted(cell);
        if world.resource::<StreamedLaneGraph>().is_none() {
            if wanted.is_none() {
                return;
            }
            world.insert_resource(StreamedLaneGraph::new(self.settings));
        }
        let Some(lanes) = world.resource_mut::<StreamedLaneGraph>() else {
            return;
        };
        let have = lanes.cells.get(&cell);
        if let (Some((_, now)), Some((_, want))) = (have, &wanted)
            && Arc::ptr_eq(now, want)
        {
            return;
        }
        let key = self.layout.chunk_key(cell);
        match wanted {
            Some((layer, chunk)) => {
                // Replaces the cell's chunk in the graph in one step, or changes nothing.
                if lanes.graph.insert_chunk((*chunk).clone()).is_ok() {
                    lanes.cells.insert(cell, (layer, chunk));
                } else {
                    lanes.refused_chunks += 1;
                }
            }
            None => {
                if lanes.cells.remove(&cell).is_some() {
                    lanes.graph.remove_chunk(key);
                }
            }
        }
    }

    fn set_active(&mut self, cell: CellId, layer: Option<Option<DataLayerId>>, active: bool) {
        if let Some(staged) = self.cells.get_mut(&cell) {
            for s in staged {
                if layer.is_none_or(|layer| s.layer == layer) {
                    s.active = active;
                }
            }
        }
    }
}

impl CellPayloadKind for LaneChunkKind {
    fn name(&self) -> &'static str {
        LANE_KIND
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
            kind: LANE_KIND,
            reason,
        };
        if !self.layout.holds(cell) {
            return Err(refuse("lanes are carried by leaf cells of slab 0".into()));
        }
        let chunk = LaneChunk::decode(bytes).map_err(|err| refuse(err.to_string()))?;
        if chunk.key != self.layout.chunk_key(cell) {
            return Err(refuse("the lane chunk is for another cell".into()));
        }
        let staged = self.cells.entry(cell).or_default();
        // A chunk loaded again for the same layer takes the place of the first, and keeps its
        // place in the graph until the next change swaps it.
        let active = staged
            .iter()
            .find(|s| s.layer == layer)
            .is_some_and(|s| s.active);
        staged.retain(|s| s.layer != layer);
        staged.push(Staged {
            layer,
            chunk: Arc::new(chunk),
            active,
        });
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        self.set_active(cell, None, true);
        self.apply(cell, world);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        self.set_active(cell, None, false);
        self.apply(cell, world);
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        if self.cells.remove(&cell).is_some() {
            // Nothing is active any more: take out whatever the cell still has in the graph.
            self.apply(cell, world);
        }
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(Some(layer)), true);
        self.apply(cell, world);
    }

    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(Some(layer)), false);
        self.apply(cell, world);
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        if let Some(staged) = self.cells.get_mut(&cell) {
            staged.retain(|s| s.layer != Some(layer));
            if staged.is_empty() {
                self.cells.remove(&cell);
            }
        }
        self.apply(cell, world);
    }
}

/// Registers the `"lane"` payload kind for a world laid out as `layout`. A world whose data
/// layers carry lane chunks makes the kind itself, gives it the layers' priorities
/// ([`LaneChunkKind::set_layer_priority`]) and registers it with
/// [`Activation::register_payload_kind`].
pub fn register_lane_payload_kind(
    activation: &mut Activation,
    layout: LaneCellLayout,
    settings: LaneSettings,
) -> Result<(), WorldError> {
    activation.register_payload_kind(Box::new(LaneChunkKind::new(layout, settings)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ecs::WorldDesc;
    use euc_math::Vec3;
    use euc_nav::{ChunkLane, LaneKey, LaneKind};

    const MISSION: DataLayerId = DataLayerId(2);
    const NIGHT: DataLayerId = DataLayerId(5);

    fn layout() -> LaneCellLayout {
        // 16 leaf cells of 64 m a side.
        LaneCellLayout::new(GridDesc::new(64.0, 3, 4, 64.0).unwrap()).unwrap()
    }

    fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    /// A chunk for `c` with one eastbound lane per entry of `roads`, along the cell's middle.
    fn chunk(c: CellId, roads: &[u32]) -> LaneChunk {
        let layout = layout();
        LaneChunk {
            key: layout.chunk_key(c),
            origin: layout.cell_origin(c),
            lanes: roads
                .iter()
                .map(|road| ChunkLane {
                    key: LaneKey {
                        road: *road,
                        lane: 0,
                        reverse: false,
                    },
                    kind: LaneKind::Car,
                    width_m: 3.5,
                    speed_limit_mps: 13.9,
                    s_entry_m: 0.0,
                    s_exit_m: 64.0,
                    points: vec![
                        Vec3::new(0.0, 0.0, 4.0 * *road as f32),
                        Vec3::new(64.0, 0.0, 4.0 * *road as f32),
                    ],
                    left: None,
                    right: None,
                })
                .collect(),
            connectors: Vec::new(),
            junctions: Vec::new(),
        }
    }

    /// The roads of the lanes the graph has, ascending.
    fn roads(world: &World) -> Vec<u32> {
        let mut roads: Vec<u32> = world
            .resource::<StreamedLaneGraph>()
            .map(|lanes| lanes.graph().lanes().map(|(_, l)| l.key().road).collect())
            .unwrap_or_default();
        roads.sort_unstable();
        roads
    }

    #[test]
    fn chunk_keys_are_leaf_cells() {
        let layout = layout();
        let c = cell(9, 7);
        assert_eq!(layout.cell_of(layout.chunk_key(c)), Some(c));
        assert_eq!(layout.cell_origin(c).0, DVec3::new(64.0, 0.0, -64.0));
        // A parent cell, a cell in a slab and a cell outside the world carry no lanes.
        for other in [
            c.parent().unwrap(),
            c.with_slab(CellId::GROUND_SLAB).unwrap(),
            cell(16, 0),
        ] {
            assert_eq!(layout.cell_of(layout.chunk_key(other)), None, "{other}");
        }
        let mut bad = GridDesc::new(64.0, 3, 4, 64.0).unwrap();
        bad.leaf_size_m = -1.0;
        assert!(LaneCellLayout::new(bad).is_err());
    }

    #[test]
    fn cells_around_stay_in_the_world() {
        let layout = layout();
        let around = layout.cells_around(cell(9, 7));
        assert_eq!(around.len(), 8);
        assert!(around.windows(2).all(|w| w[0] < w[1]));
        assert!(!around.contains(&cell(9, 7)));
        assert!(around.contains(&cell(8, 6)) && around.contains(&cell(10, 8)));
        assert_eq!(
            layout.cells_around(cell(0, 0)),
            vec![cell(1, 0), cell(0, 1), cell(1, 1)]
        );
        assert_eq!(layout.cells_around(cell(15, 15)).len(), 3);
    }

    #[test]
    fn a_layer_chunk_wins_by_priority_and_gives_the_base_back() {
        let c = cell(9, 7);
        let mut world = World::new(WorldDesc::default());
        let mut kind = LaneChunkKind::new(layout(), LaneSettings::default());
        kind.set_layer_priority(MISSION, 20);
        kind.set_layer_priority(NIGHT, 10);
        assert_eq!((kind.name(), kind.server_relevant()), ("lane", true));

        kind.on_loaded(c, None, &chunk(c, &[1, 2, 3]).encode(), &mut world)
            .unwrap();
        assert_eq!(kind.staged_cells(), 1);
        assert!(world.resource::<StreamedLaneGraph>().is_none());
        kind.on_activate(c, &mut world);
        assert_eq!(roads(&world), vec![1, 2, 3]);
        let lanes = world.resource::<StreamedLaneGraph>().unwrap();
        assert_eq!(lanes.cell_chunk(c), Some(None));
        assert_eq!(lanes.cells().collect::<Vec<_>>(), vec![c]);

        // Night closes road 2; the mission closes roads 1 and 2.
        kind.on_loaded(c, Some(NIGHT), &chunk(c, &[1, 3]).encode(), &mut world)
            .unwrap();
        kind.on_layer_activate(c, NIGHT, &mut world);
        assert_eq!(roads(&world), vec![1, 3]);
        kind.on_loaded(c, Some(MISSION), &chunk(c, &[3]).encode(), &mut world)
            .unwrap();
        kind.on_layer_activate(c, MISSION, &mut world);
        assert_eq!(roads(&world), vec![3]);
        let lanes = world.resource::<StreamedLaneGraph>().unwrap();
        assert_eq!(lanes.cell_chunk(c), Some(Some(MISSION)));
        // Whichever goes on first, the mission's chunk stays in while it is on.
        kind.on_layer_deactivate(c, NIGHT, &mut world);
        kind.on_layer_activate(c, NIGHT, &mut world);
        assert_eq!(roads(&world), vec![3]);

        kind.on_layer_deactivate(c, MISSION, &mut world);
        kind.on_layer_unloaded(c, MISSION, &mut world);
        assert_eq!(roads(&world), vec![1, 3]);
        kind.on_layer_deactivate(c, NIGHT, &mut world);
        kind.on_layer_unloaded(c, NIGHT, &mut world);
        assert_eq!(roads(&world), vec![1, 2, 3]);

        kind.on_deactivate(c, &mut world);
        kind.on_unloaded(c, &mut world);
        let lanes = world.resource::<StreamedLaneGraph>().unwrap();
        assert_eq!(lanes.graph().lane_count(), 0);
        assert_eq!(lanes.graph().chunk_keys().count(), 0);
        assert_eq!(lanes.cells().count(), 0);
        assert_eq!(lanes.refused_chunks(), 0);
        assert_eq!(kind.staged_cells(), 0);
    }

    #[test]
    fn a_chunk_for_another_cell_is_refused() {
        let (c, other) = (cell(9, 7), cell(3, 3));
        let mut world = World::new(WorldDesc::default());
        let mut kind = LaneChunkKind::new(layout(), LaneSettings::default());
        let refused = [
            (other, chunk(c, &[1]).encode(), "another cell"),
            (c, b"junk".to_vec(), "not a lane chunk"),
            (
                c.parent().unwrap(),
                chunk(c.parent().unwrap(), &[1]).encode(),
                "leaf cells",
            ),
        ];
        for (at, bytes, why) in refused {
            let err = kind.on_loaded(at, None, &bytes, &mut world).unwrap_err();
            match err {
                WorldError::PayloadDecode { kind, reason, .. } => {
                    assert_eq!(kind, "lane");
                    assert!(reason.contains(why), "{reason}");
                }
                err => panic!("{err}"),
            }
        }
        assert_eq!(kind.staged_cells(), 0);
        assert!(world.resource::<StreamedLaneGraph>().is_none());

        // Two cells whose chunks carry the same lane: the second is refused and counted, and
        // the graph keeps the first.
        kind.on_loaded(c, None, &chunk(c, &[1]).encode(), &mut world)
            .unwrap();
        kind.on_activate(c, &mut world);
        let mut twin = chunk(other, &[1]);
        twin.origin = layout().cell_origin(other);
        kind.on_loaded(other, None, &twin.encode(), &mut world)
            .unwrap();
        kind.on_activate(other, &mut world);
        let lanes = world.resource::<StreamedLaneGraph>().unwrap();
        assert_eq!(lanes.refused_chunks(), 1);
        assert_eq!(lanes.cells().collect::<Vec<_>>(), vec![c]);
        kind.on_deactivate(other, &mut world);
        kind.on_unloaded(other, &mut world);
        assert_eq!(roads(&world), vec![1]);
    }
}
