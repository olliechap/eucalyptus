//! WPART-30: a payload kind can stage a cell's data in the cell's own arena, through the
//! `CellStaging` it is handed; a kind that does not keeps working as before.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_memory::{ArenaSlice, CellArenaConfig};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellPayloadKind, CellStaging, CellState, CellStreamer,
    DataLayerId, GridDesc, KindBytes, LayerState, ManifestLayer, PartitionRole, PayloadRecord,
    ScriptedIo, StagedSlice, StreamConfig, WorldError, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const TILES: &str = "tiles";
const NIGHT: DataLayerId = DataLayerId(1);

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

/// A tile payload: `count` little-endian `u32` heights.
fn tile(first: u32, count: u32) -> Vec<u8> {
    (first..first + count).flat_map(u32::to_le_bytes).collect()
}

type Log = Arc<Mutex<Vec<String>>>;

/// Decodes a tile into heights and stages them in the cell's arena when it has one, on the
/// heap when it does not, and checks them when the cell activates.
struct Stager {
    in_arena: BTreeMap<CellId, ArenaSlice<u32>>,
    on_heap: BTreeMap<(CellId, Option<DataLayerId>), Vec<u32>>,
    log: Log,
}

impl Stager {
    fn decode(bytes: &[u8]) -> Vec<u32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect()
    }
}

impl CellPayloadKind for Stager {
    fn name(&self) -> &'static str {
        TILES
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        world: &mut World,
    ) -> Result<(), WorldError> {
        self.on_loaded_staged(cell, layer, bytes, &CellStaging::heap(cell), world)
    }

    fn on_loaded_staged(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        staging: &CellStaging<'_>,
        _world: &mut World,
    ) -> Result<(), WorldError> {
        assert_eq!(staging.cell(), cell);
        let heights = Self::decode(bytes);
        match staging.store(&heights)? {
            Some(at) => {
                assert_eq!(staging.read(at), Some(&heights[..]));
                self.in_arena.insert(cell, at);
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("arena {cell} {layer:?} {}", heights.len()));
            }
            None => {
                self.on_heap.insert((cell, layer), heights);
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("heap {cell} {layer:?}"));
            }
        }
        Ok(())
    }

    fn on_activate(&mut self, _cell: CellId, _world: &mut World) {
        panic!("the staged variant is called");
    }

    fn on_activate_staged(&mut self, cell: CellId, staging: &CellStaging<'_>, _world: &mut World) {
        let sum: u64 = self
            .in_arena
            .get(&cell)
            .and_then(|at| staging.read(*at))
            .map_or(0, |heights| heights.iter().map(|h| u64::from(*h)).sum());
        self.log
            .lock()
            .unwrap()
            .push(format!("activate {cell} sum={sum}"));
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, _world: &mut World) {
        let len = self.on_heap.get(&(cell, Some(layer))).map_or(0, Vec::len);
        self.log
            .lock()
            .unwrap()
            .push(format!("layer {cell} {layer:?} {len}"));
    }

    fn on_deactivate(&mut self, _cell: CellId, _world: &mut World) {}

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.in_arena.remove(&cell);
        self.on_heap.retain(|(c, _), _| *c != cell);
    }
}

/// A kind written before WPART-30: only the old methods.
struct Plain {
    log: Log,
}

impl CellPayloadKind for Plain {
    fn name(&self) -> &'static str {
        "plain"
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        _layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        self.log
            .lock()
            .unwrap()
            .push(format!("plain loaded {cell} {}", bytes.len()));
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, _world: &mut World) {
        self.log
            .lock()
            .unwrap()
            .push(format!("plain activate {cell}"));
    }

    fn on_deactivate(&mut self, _cell: CellId, _world: &mut World) {}

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.log
            .lock()
            .unwrap()
            .push(format!("plain unloaded {cell}"));
    }
}

type Payload = (CellId, &'static str, Option<DataLayerId>, Vec<u8>);

fn asset(index: usize) -> AssetId {
    AssetId(index as u128 + 1)
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    log: Log,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[Payload], arenas: CellArenaConfig) -> Self {
        let mut builder = ManifestBuilder::new(GridDesc::default());
        builder.add_layer(ManifestLayer {
            id: NIGHT,
            kind: euc_world::DataLayerKind::Base,
            priority: 0,
            replicated: false,
        });
        let mut io = ScriptedIo::new(2);
        for (i, (c, kind, layer, bytes)) in payloads.iter().enumerate() {
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: payload_kind_hash(kind),
                    layer: *layer,
                    asset: asset(i),
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(asset(i), 0, bytes.clone());
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let log = Log::default();
        let mut activation = Activation::new(PartitionRole::Client).with_cell_arenas(arenas);
        activation
            .register_payload_kind(Box::new(Stager {
                in_arena: BTreeMap::new(),
                on_heap: BTreeMap::new(),
                log: Arc::clone(&log),
            }))
            .unwrap();
        activation
            .register_payload_kind(Box::new(Plain {
                log: Arc::clone(&log),
            }))
            .unwrap();
        Self {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
            log,
            tick: 0,
        }
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let mut activator = self.activation.with_world(&mut self.world);
            self.streamer
                .update(self.tick, &mut self.io, &mut activator);
        }
    }

    fn used(&self, c: CellId) -> Option<usize> {
        self.activation
            .cell_arenas()
            .get(c.to_bits())
            .map(|arena| arena.used_bytes())
    }

    fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }
}

#[test]
fn a_kind_stages_its_data_in_the_cells_arena_and_reads_it_back() {
    let (a, b) = (cell(5, 5), cell(6, 5));
    let mut rig = Rig::new(
        &[
            (a, TILES, None, tile(1, 1_000)),
            (b, TILES, None, tile(1, 10)),
        ],
        CellArenaConfig::default(),
    );
    rig.streamer.set_wanted(a, true, None);
    rig.streamer.set_wanted(b, true, None);
    rig.run(10);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.streamer.state(b), CellState::Active);
    assert_eq!(
        rig.take_log(),
        [
            format!("arena {a} None 1000"),
            format!("activate {a} sum=500500"),
            format!("arena {b} None 10"),
            format!("activate {b} sum=55"),
        ]
    );
    // What the kind staged is the cell's: its arena holds the heights, and only the cell's.
    assert!(rig.used(a).unwrap() >= 4_000);
    assert!(rig.used(b).unwrap() >= 40 && rig.used(b).unwrap() < 4_000);
    // The cell goes: its arena with it, after the kind's own `on_unloaded`.
    rig.streamer.set_wanted(a, false, None);
    rig.run(10);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert_eq!(rig.used(a), None);
    assert!(rig.used(b).is_some());
}

#[test]
fn a_layer_switched_on_later_stages_on_the_heap_and_one_with_the_cell_in_the_arena() {
    let c = cell(7, 7);
    let mut rig = Rig::new(
        &[
            (c, TILES, None, tile(1, 4)),
            (c, TILES, Some(NIGHT), tile(100, 30)),
        ],
        CellArenaConfig::default(),
    );
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    let staged = rig.used(c).unwrap();
    rig.take_log();
    for _ in 0..3 {
        rig.streamer.set_layer_state(NIGHT, LayerState::Active);
        rig.run(10);
        assert_eq!(
            rig.take_log(),
            [
                format!("heap {c} Some(DataLayerId(1))"),
                format!("layer {c} DataLayerId(1) 30"),
            ]
        );
        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.run(10);
    }
    assert_eq!(
        rig.used(c),
        Some(staged),
        "a later layer never grows the arena"
    );

    // A layer that is on when the cell loads comes with it, into the arena.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.streamer.set_wanted(c, false, None);
    rig.run(10);
    rig.take_log();
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    let log = rig.take_log();
    assert!(log.contains(&format!("arena {c} None 4")), "{log:?}");
    assert!(
        log.contains(&format!("arena {c} Some(DataLayerId(1)) 30")),
        "{log:?}"
    );
    assert!(rig.used(c).unwrap() >= staged + 120);
}

#[test]
fn a_kind_with_only_the_old_methods_is_called_as_before() {
    let c = cell(9, 2);
    let mut rig = Rig::new(
        &[(c, "plain", None, vec![3; 17])],
        CellArenaConfig::default(),
    );
    rig.streamer.set_wanted(c, true, None);
    rig.run(10);
    rig.streamer.set_wanted(c, false, None);
    rig.run(10);
    assert_eq!(
        rig.take_log(),
        [
            format!("plain loaded {c} 17"),
            format!("plain activate {c}"),
            format!("plain unloaded {c}"),
        ]
    );
    assert!(rig.activation.cell_arenas().is_empty());
}

#[test]
fn a_store_the_arena_refuses_fails_the_cell_with_nothing_left() {
    let c = cell(1, 1);
    // One page of address space a cell; the tile needs 64 KiB.
    let arenas = CellArenaConfig {
        reserve_bytes: 4 << 10,
        commit_step_bytes: 0,
        ..CellArenaConfig::default()
    };
    let mut rig = Rig::new(&[(c, TILES, None, tile(0, 16 << 10))], arenas);
    rig.streamer.set_wanted(c, true, None);
    rig.run(4);
    let failure = rig.streamer.failure(c).map(str::to_string);
    assert!(
        failure
            .as_deref()
            .is_some_and(|f| f.contains("could not stage 65536 bytes in its arena")),
        "{failure:?}"
    );
    assert_ne!(rig.streamer.state(c), CellState::Active);
    assert!(!rig
        .take_log()
        .iter()
        .any(|line| line.starts_with("activate")));
    // Undone, and never active however often it is retried; let go, nothing is left.
    rig.run(200);
    assert_ne!(rig.streamer.state(c), CellState::Active);
    rig.streamer.set_wanted(c, false, None);
    rig.run(10);
    assert_eq!(rig.streamer.state(c), CellState::Unloaded);
    assert!(rig.activation.cell_arenas().is_empty());
    assert!(!rig
        .take_log()
        .iter()
        .any(|line| line.starts_with("activate")));
}

/// TERR-29: `stage` moves decoded values into the cell's arena for as long as the result is
/// kept, and keeps them on the heap with no arena.
#[test]
fn staged_values_live_in_the_arena_and_outlive_the_callback() {
    let c = cell(2, 2);
    let mut arenas = euc_memory::CellArenas::new(CellArenaConfig::default());
    let arena = arenas.open(c.to_bits()).unwrap();
    let staging = CellStaging::new(c, Some(arena));
    let heights: Vec<u32> = (0..10_000).collect();
    let staged = staging.stage(heights.clone()).unwrap();
    assert!(staged.in_arena());
    assert_eq!(&*staged, &heights[..]);
    // The arena's row grew by the values.
    let row = arenas.get(c.to_bits()).unwrap().memory();
    assert!(row.used_bytes >= 40_000, "{row:?}");
    // Kept past the callback and the release: still the same values.
    let kept = staged.clone();
    arenas.release(c.to_bits());
    assert_eq!(kept, StagedSlice::from(heights.clone()));
    assert_eq!(kept.into_vec(), heights);

    let heap = CellStaging::heap(c).stage(vec![1u16, 2, 3]).unwrap();
    assert!(!heap.in_arena());
    assert_eq!(&*heap, &[1u16, 2, 3][..]);

    // A store the arena refuses is a budget error, as `store`'s is.
    let mut small = euc_memory::CellArenas::new(CellArenaConfig {
        reserve_bytes: 4 << 10,
        commit_step_bytes: 0,
        ..CellArenaConfig::default()
    });
    let arena = small.open(c.to_bits()).unwrap();
    let refused = CellStaging::new(c, Some(arena)).stage(vec![0u8; 64 << 10]);
    assert!(matches!(refused, Err(WorldError::Budget(_))), "{refused:?}");
}

/// TERR-33: what a kind stores in a cell's arena is counted to that kind and that cell, not to
/// another kind; the report lists every kind in registration order, a heap store adds nothing,
/// and the count goes with the cell.
#[test]
fn the_report_counts_what_each_kind_stored_in_each_cell() {
    let (a, b) = (cell(5, 5), cell(6, 5));
    let mut rig = Rig::new(
        &[
            (a, TILES, None, tile(1, 1_000)),
            (a, "plain", None, tile(1, 50)),
            (b, TILES, None, tile(1, 10)),
            (b, TILES, Some(NIGHT), tile(1, 30)),
        ],
        CellArenaConfig::default(),
    );
    rig.streamer.set_wanted(a, true, None);
    rig.streamer.set_wanted(b, true, None);
    rig.run(10);
    let report = rig.activation.memory_report();
    let tiles = |bytes| KindBytes { kind: TILES, bytes };
    assert_eq!(
        report.kinds,
        [
            tiles(4_040),
            KindBytes {
                kind: "plain",
                bytes: 0
            }
        ]
    );
    let rows: Vec<_> = report
        .cells
        .iter()
        .map(|row| (CellId::from_bits(row.arena.cell), row.kinds.clone()))
        .collect();
    assert_eq!(rows, [(a, vec![tiles(4_000)]), (b, vec![tiles(40)])]);
    assert!(report.cells[0].arena.used_bytes >= 4_000);

    // A layer switched on later stages on the heap: no arena, nothing counted.
    rig.streamer.set_layer_state(NIGHT, LayerState::Active);
    rig.run(10);
    assert_eq!(rig.activation.memory_report(), report);

    // The cell goes, and its count with it.
    rig.streamer.set_wanted(a, false, None);
    rig.run(10);
    let after = rig.activation.memory_report();
    assert_eq!(after.staged_bytes(TILES), 40);
    assert_eq!(after.cells.len(), 1);
    assert_eq!(after.cells[0].staged_bytes(TILES), 40);
}

/// A kind whose staging takes `ticks` polls, as a job's would, and then fails if it is told to.
struct Slow {
    ticks: u32,
    fail: bool,
    waiting: BTreeMap<(CellId, Option<DataLayerId>), u32>,
    log: Log,
}

impl CellPayloadKind for Slow {
    fn name(&self) -> &'static str {
        "slow"
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        _bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        self.waiting.insert((cell, layer), self.ticks);
        Ok(())
    }

    fn staged_ready(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        world: &mut World,
    ) -> Result<bool, WorldError> {
        let left = self.waiting.get_mut(&(cell, layer)).unwrap();
        self.log.lock().unwrap().push(format!(
            "ready? {layer:?} left={left} alive={}",
            world.alive_count()
        ));
        if *left > 0 {
            *left -= 1;
            return Ok(false);
        }
        if self.fail {
            return Err(WorldError::Budget("the job failed".into()));
        }
        Ok(true)
    }

    fn on_activate(&mut self, _cell: CellId, world: &mut World) {
        let alive = world.alive_count();
        self.log.lock().unwrap().push(format!("live alive={alive}"));
    }

    fn on_deactivate(&mut self, _cell: CellId, _world: &mut World) {}

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.waiting.retain(|(c, _), _| *c != cell);
        self.log.lock().unwrap().push("unloaded".into());
    }
}

/// PHYS-06c: a cell, and a layer switched on later, spawn nothing until every kind says what it
/// staged is ready; the kind is asked once a tick and never again; an error fails the cell.
#[test]
fn nothing_is_spawned_before_every_kind_is_ready() {
    let c = cell(4, 4);
    let entities = |guid| {
        let mut builder = euc_world_cook::EntityPayloadBuilder::new();
        builder.add_entity(guid);
        builder.finish().unwrap()
    };
    let payloads = [
        (c, "slow", None, vec![1]),
        (c, euc_world::ENTITIES_KIND, None, entities(11)),
        (c, "slow", Some(NIGHT), vec![1]),
        (c, euc_world::ENTITIES_KIND, Some(NIGHT), entities(12)),
    ];
    let rig = |fail| {
        let mut rig = Rig::new(&payloads, CellArenaConfig::default());
        let slow = Slow {
            ticks: 2,
            fail,
            waiting: BTreeMap::new(),
            log: Arc::clone(&rig.log),
        };
        rig.activation
            .register_payload_kind(Box::new(slow))
            .unwrap();
        rig.streamer.set_wanted(c, true, None);
        rig.run(12);
        rig
    };
    let polls = |layer: &str, alive: usize| {
        [2, 1, 0].map(|left| format!("ready? {layer} left={left} alive={alive}"))
    };

    let mut good = rig(false);
    assert_eq!(good.streamer.state(c), CellState::Active);
    let mut expected = polls("None", 0).to_vec();
    expected.push("live alive=1".into());
    assert_eq!(good.take_log(), expected);
    good.streamer.set_layer_state(NIGHT, LayerState::Active);
    good.run(12);
    let mut expected = polls("Some(DataLayerId(1))", 1).to_vec();
    expected.push("live alive=2".into());
    assert_eq!(good.take_log(), expected);

    let bad = rig(true);
    assert_eq!(
        bad.streamer.failure(c),
        Some("streaming budget exceeded: the job failed")
    );
    let mut expected = polls("None", 0).to_vec();
    expected.push("unloaded".into());
    assert_eq!(bad.take_log(), expected);
    assert_eq!(bad.world.alive_count(), 0);
}
