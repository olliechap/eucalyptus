//! Lane chunks on world partition's fake IO (NAV-16): cooked cells stream in, their lanes join
//! the lanes of the cells beside them in the world's lane graph, a data layer's chunk (a road
//! closure) stands in for the cell's while it is on, and everything leaves with its cell.
//!
//! The road network is generated here: a two-way avenue east across three cells and a two-way
//! cross street meeting it at a four-way junction just inside the middle cell, so the
//! junction's west arm ends in the cell before it. The cook is what a world's lane cook does
//! for each cell: the cell's road data and its neighbours' into `cook_lane_cell`.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::{LaneChunk, LaneCost, LaneGraph, LaneId, LaneKey, LaneKind, LaneSettings, NavError};
use euc_nav_build::{
    cook_lane_cell, JunctionArmInput, JunctionInput, LaneCellInput, LaneRunInput, LaneTravel,
};
use euc_nav_world::{LaneCellLayout, LaneChunkKind, StreamedLaneGraph, LANE_KIND};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, DataLayerId, DataLayerKind,
    GridDesc, LayerState, ManifestLayer, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig,
    WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const LANE: u64 = payload_kind_hash(LANE_KIND);
const NIGHT: DataLayerId = DataLayerId(1);
const MISSION: DataLayerId = DataLayerId(2);
const AVENUE: u32 = 1;
const CROSS: u32 = 2;
const JUNCTION: u32 = 7;

fn layout() -> LaneCellLayout {
    // 16 leaf cells of 64 m a side; cell (8, 8) starts at the world origin.
    LaneCellLayout::new(GridDesc::new(64.0, 3, 4, 64.0).unwrap()).unwrap()
}

/// The cell `dx` cells east of the one at the world origin: west (0), middle (1), east (2).
fn cell(dx: u32) -> CellId {
    CellId::new(0, 8 + dx, 8, 0).unwrap()
}

/// A straight road's two lanes (one each way, 3.5 m wide) over `span` of road distance. The
/// road runs from `a` along `dir` (world x, z), its distance counted from `a`. Runs are cut
/// every 8 m and at the cell edges, and each piece goes to the cell its middle is in, as
/// terrain's road cook cuts them.
fn road(
    id: u32,
    a: (f64, f64),
    dir: (f64, f64),
    span: (f32, f32),
    closed_in: &[CellId],
    out: &mut Vec<LaneCellInput>,
) {
    let layout = layout();
    let at = |s: f32| (a.0 + dir.0 * f64::from(s), a.1 + dir.1 * f64::from(s));
    let cell_at = |s: f32| {
        CellId::from_world(
            WorldPos(DVec3::new(at(s).0, 0.0, at(s).1)),
            0,
            layout.grid(),
        )
    };
    let mut cuts = vec![span.0];
    let mut s = (span.0 / 8.0).floor() * 8.0 + 8.0;
    while s < span.1 {
        cuts.push(s);
        s += 8.0;
    }
    cuts.push(span.1);
    let mut pieces: Vec<(CellId, Vec<f32>)> = Vec::new();
    for w in cuts.windows(2) {
        let c = cell_at((w[0] + w[1]) * 0.5);
        match pieces.last_mut() {
            Some((last, cut)) if *last == c => cut.push(w[1]),
            _ => pieces.push((c, vec![w[0], w[1]])),
        }
    }
    let right = (-dir.1, dir.0);
    for (c, cut) in pieces {
        if closed_in.contains(&c) {
            continue;
        }
        let origin = layout.cell_origin(c);
        let input = match out.iter_mut().position(|i| i.chunk == layout.chunk_key(c)) {
            Some(i) => &mut out[i],
            None => {
                out.push(LaneCellInput {
                    chunk: layout.chunk_key(c),
                    origin,
                    runs: Vec::new(),
                    junctions: Vec::new(),
                });
                out.last_mut().unwrap()
            }
        };
        for (lane, offset, travel) in [
            (0u8, -1.75, LaneTravel::Backward),
            (1, 1.75, LaneTravel::Forward),
        ] {
            let points = cut
                .iter()
                .map(|s| {
                    let (x, z) = at(*s);
                    Vec3::new(
                        (x + right.0 * offset - origin.0.x) as f32,
                        0.0,
                        (z + right.1 * offset - origin.0.z) as f32,
                    )
                })
                .collect();
            input.runs.push(LaneRunInput {
                road: id,
                lane,
                kind: LaneKind::Car,
                travel,
                width_m: 3.5,
                speed_limit_mps: 13.9,
                s_start_m: cut[0],
                s_end_m: *cut.last().unwrap(),
                points,
            });
        }
    }
}

/// Every cell's road data. The avenue runs east along z = 32 from x = 0 to 192, the cross
/// street north along x = 72 from z = 4 to 60, and they meet at x = 72, z = 32: the junction
/// (radius 12) is in the middle cell and its west arm, at x = 60, is in the west cell.
/// `closed` takes a road out of the cells given, as a closure layer's cook does.
fn roads(closed: &[(u32, CellId)]) -> Vec<LaneCellInput> {
    let closed_in = |road: u32| -> Vec<CellId> {
        closed
            .iter()
            .filter(|(r, _)| *r == road)
            .map(|(_, c)| *c)
            .collect()
    };
    let mut cells = Vec::new();
    road(
        AVENUE,
        (0.0, 32.0),
        (1.0, 0.0),
        (0.0, 60.0),
        &closed_in(AVENUE),
        &mut cells,
    );
    road(
        AVENUE,
        (0.0, 32.0),
        (1.0, 0.0),
        (84.0, 192.0),
        &closed_in(AVENUE),
        &mut cells,
    );
    road(
        CROSS,
        (72.0, 4.0),
        (0.0, 1.0),
        (0.0, 16.0),
        &closed_in(CROSS),
        &mut cells,
    );
    road(
        CROSS,
        (72.0, 4.0),
        (0.0, 1.0),
        (40.0, 56.0),
        &closed_in(CROSS),
        &mut cells,
    );
    let layout = layout();
    let middle = layout.chunk_key(cell(1));
    let input = cells.iter_mut().find(|c| c.chunk == middle).unwrap();
    input.junctions.push(JunctionInput {
        id: JUNCTION,
        pos: Vec3::new(8.0, 0.0, 32.0),
        radius_m: 12.0,
        arms: vec![
            JunctionArmInput {
                road: AVENUE,
                s_m: 60.0,
            },
            JunctionArmInput {
                road: CROSS,
                s_m: 16.0,
            },
            JunctionArmInput {
                road: AVENUE,
                s_m: 84.0,
            },
            JunctionArmInput {
                road: CROSS,
                s_m: 40.0,
            },
        ],
    });
    cells
}

/// Cooks a cell's chunk from its road data and the road data of the cells around it, with
/// `closed` roads taken out of the cell itself.
fn cook(c: CellId, closed: &[u32]) -> LaneChunk {
    let layout = layout();
    let closures: Vec<(u32, CellId)> = closed.iter().map(|r| (*r, c)).collect();
    let mut all = roads(&closures);
    let key = layout.chunk_key(c);
    let own = match all.iter().position(|i| i.chunk == key) {
        Some(i) => all.swap_remove(i),
        None => LaneCellInput {
            chunk: key,
            origin: layout.cell_origin(c),
            runs: Vec::new(),
            junctions: Vec::new(),
        },
    };
    let around_cells = layout.cells_around(c);
    let around: Vec<LaneCellInput> = roads(&[])
        .into_iter()
        .filter(|i| {
            layout
                .cell_of(i.chunk)
                .is_some_and(|n| around_cells.contains(&n))
        })
        .collect();
    cook_lane_cell(&own, &around, &LaneSettings::default()).unwrap()
}

type Payload = (CellId, Option<DataLayerId>, Vec<u8>);

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[Payload], role: PartitionRole) -> Rig {
        let layout = layout();
        let mut builder = ManifestBuilder::new(*layout.grid());
        // Mission content outranks night content.
        let layers = [
            (NIGHT, DataLayerKind::TimeOfDay, 10),
            (MISSION, DataLayerKind::Mission, 20),
        ];
        for (id, kind, priority) in layers {
            builder.add_layer(ManifestLayer {
                id,
                kind,
                priority,
                replicated: false,
            });
        }
        let mut io = ScriptedIo::new(3);
        for (c, layer, bytes) in payloads {
            let which = layer.map_or(0, |l| u128::from(l.0) + 1);
            let id = AssetId((which << 80) | (u128::from(c.to_bits()) << 1) | 1);
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: LANE,
                    layer: *layer,
                    asset: id,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(id, 0, bytes.clone());
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(role);
        let mut kind = LaneChunkKind::new(layout, LaneSettings::default());
        for layer in manifest.layers() {
            activation.set_layer_priority(layer.id, layer.priority);
            kind.set_layer_priority(layer.id, layer.priority);
        }
        activation.register_payload_kind(Box::new(kind)).unwrap();
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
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

    fn want(&mut self, cells: &[u32], wanted: bool) {
        for dx in cells {
            self.streamer.set_wanted(cell(*dx), wanted, None);
        }
        self.run(12);
    }

    fn lanes(&self) -> &StreamedLaneGraph {
        self.world
            .resource::<StreamedLaneGraph>()
            .expect("lane graph")
    }

    fn graph(&self) -> &LaneGraph {
        self.lanes().graph()
    }

    /// The eastbound avenue lane entered at `s_entry_m`, if it is loaded.
    fn east(&self, s_entry_m: f32) -> Option<LaneId> {
        lane(self.graph(), AVENUE, false, s_entry_m)
    }

    /// The route east along the avenue from the west cell into the east cell, and its length.
    fn across(&self) -> Result<f64, NavError> {
        let (Some(from), Some(to)) = (self.east(0.0), self.east(128.0)) else {
            return Err(NavError::NoLaneRoute);
        };
        self.graph()
            .route((from, 5.0), (to, 40.0), &LaneCost::default())
            .map(|route| route.length_m)
    }

    /// The route from the west cell's eastbound lane onto the cross street going north.
    fn north(&self) -> Result<f64, NavError> {
        let (Some(from), Some(to)) = (self.east(0.0), lane(self.graph(), CROSS, false, 40.0))
        else {
            return Err(NavError::NoLaneRoute);
        };
        self.graph()
            .route((from, 5.0), (to, 10.0), &LaneCost::default())
            .map(|route| route.length_m)
    }
}

/// The loaded lane of `road` going the road's way (or against it) entered at `s_entry_m`.
fn lane(graph: &LaneGraph, road: u32, reverse: bool, s_entry_m: f32) -> Option<LaneId> {
    let key = LaneKey {
        road,
        lane: if reverse { 0 } else { 1 },
        reverse,
    };
    graph
        .lanes()
        .find(|(_, l)| l.key() == key && (l.s_entry_m() - s_entry_m).abs() < 0.01)
        .map(|(id, _)| id)
}

fn base_world() -> Vec<Payload> {
    (0..3)
        .map(|dx| (cell(dx), None, cook(cell(dx), &[]).encode()))
        .collect()
}

#[test]
fn lanes_arrive_with_their_cell_and_leave_with_it() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Client);
    assert_eq!(
        rig.activation.payload_kinds().collect::<Vec<_>>(),
        vec!["lane"]
    );
    rig.want(&[0], true);
    assert_eq!(rig.streamer.state(cell(0)), CellState::Active);
    assert_eq!(rig.lanes().cells().collect::<Vec<_>>(), vec![cell(0)]);
    assert_eq!(rig.lanes().cell_chunk(cell(0)), Some(None));
    let key = layout().chunk_key(cell(0));
    assert_eq!(rig.graph().chunk_keys().collect::<Vec<_>>(), vec![key]);
    // The west cell has the avenue's two lanes, nothing else.
    assert_eq!(rig.graph().lane_count(), 2);
    assert!(rig.graph().lanes().all(|(_, l)| l.chunk() == key));

    rig.want(&[1], true);
    rig.want(&[0], false);
    assert_eq!(rig.streamer.state(cell(0)), CellState::Unloaded);
    assert_eq!(rig.lanes().cells().collect::<Vec<_>>(), vec![cell(1)]);
    // The middle cell: the avenue's two lanes east of the junction and the cross street's four.
    assert_eq!(rig.graph().lane_count(), 6);
    assert!(rig.east(0.0).is_none());

    rig.want(&[1], false);
    assert_eq!(rig.graph().lane_count(), 0);
    assert_eq!(rig.graph().chunk_keys().count(), 0);
    assert_eq!(rig.lanes().cells().count(), 0);
    assert_eq!(rig.lanes().refused_chunks(), 0);
    assert_eq!(rig.activation.counters().unknown_kind_payloads, 0);
}

#[test]
fn a_route_crosses_a_cell_edge() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Client);
    rig.want(&[0, 2], true);
    assert!(rig.across().is_err(), "the middle cell is not there");

    rig.want(&[1], true);
    let length = rig
        .across()
        .expect("a route through the junction into the east cell");
    // From 5 m along the west cell's lane to 40 m along the east cell's: about 163 m.
    assert!((length - 163.0).abs() < 1.0, "{length} m");
    // The route goes west lane, junction curve, middle lane, east lane.
    let (from, to) = (rig.east(0.0).unwrap(), rig.east(128.0).unwrap());
    let route = rig
        .graph()
        .route((from, 5.0), (to, 40.0), &LaneCost::default())
        .unwrap();
    let chunks: Vec<_> = route
        .steps
        .iter()
        .map(|step| rig.graph().lane(step.lane).unwrap().chunk())
        .collect();
    let keys: Vec<_> = (0..3).map(|dx| layout().chunk_key(cell(dx))).collect();
    assert_eq!(chunks, keys);
    assert!(rig.north().is_ok());

    // The middle cell goes: its lane ids stop resolving and the route is gone.
    let middle = rig.east(84.0).unwrap();
    rig.want(&[1], false);
    assert!(rig.graph().lane(middle).is_none());
    assert!(matches!(rig.across(), Err(NavError::NoLaneRoute)));

    // And comes back, after the others left and came back in the other order: the joins do
    // not depend on which cell arrived first.
    rig.want(&[0, 2], false);
    rig.want(&[1], true);
    rig.want(&[2], true);
    rig.want(&[0], true);
    let again = rig.across().expect("a route after all three came back");
    assert!((again - length).abs() < 1e-6, "{again} and {length}");
    assert_eq!(rig.lanes().refused_chunks(), 0);
}

#[test]
fn a_closure_layer_swaps_in_and_gives_the_base_back() {
    let closed = cook(cell(1), &[AVENUE]);
    let mut payloads = base_world();
    payloads.push((cell(1), Some(MISSION), closed.encode()));

    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    rig.want(&[0, 1, 2], true);
    let open = rig.across().unwrap();
    for _ in 0..2 {
        rig.streamer.set_layer_state(MISSION, LayerState::Active);
        rig.run(12);
        assert!(rig.streamer.layers_settled());
        assert_eq!(rig.lanes().cell_chunk(cell(1)), Some(Some(MISSION)));
        // The avenue is closed in the middle cell: no way east, but the turn north is open.
        assert!(rig.east(84.0).is_none());
        assert!(matches!(rig.across(), Err(NavError::NoLaneRoute)));
        assert!(rig.north().is_ok());

        rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
        rig.run(12);
        assert!(rig.streamer.layers_settled());
        assert_eq!(rig.lanes().cell_chunk(cell(1)), Some(None));
        assert_eq!(rig.across().unwrap(), open);
    }
    assert_eq!(rig.streamer.counters().deactivated, 0);

    // With the layer on before the cell loads, the closure is there from the start, and the
    // base comes back when the layer goes.
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.want(&[0, 1, 2], true);
    assert!(rig.across().is_err());
    rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
    rig.run(12);
    assert_eq!(rig.across().unwrap(), open);
    // The cell goes with the layer on: nothing is left behind.
    rig.streamer.set_layer_state(MISSION, LayerState::Active);
    rig.run(12);
    rig.want(&[0, 1, 2], false);
    assert_eq!(rig.graph().lane_count(), 0);
    assert_eq!(rig.graph().chunk_keys().count(), 0);
    assert_eq!(rig.lanes().refused_chunks(), 0);
}

#[test]
fn the_higher_priority_layer_wins() {
    let mut payloads = base_world();
    // The mission closes the avenue in the middle cell; night closes the cross street.
    payloads.push((cell(1), Some(MISSION), cook(cell(1), &[AVENUE]).encode()));
    payloads.push((cell(1), Some(NIGHT), cook(cell(1), &[CROSS]).encode()));
    for order in [[NIGHT, MISSION], [MISSION, NIGHT]] {
        let mut rig = Rig::new(&payloads, PartitionRole::Client);
        rig.want(&[0, 1, 2], true);
        for layer in order {
            rig.streamer.set_layer_state(layer, LayerState::Active);
            rig.run(12);
        }
        assert_eq!(
            rig.lanes().cell_chunk(cell(1)),
            Some(Some(MISSION)),
            "{order:?}"
        );
        assert!(rig.across().is_err() && rig.north().is_ok(), "{order:?}");
        // The mission ends: night's closure takes over, then the base.
        rig.streamer.set_layer_state(MISSION, LayerState::Inactive);
        rig.run(12);
        assert_eq!(
            rig.lanes().cell_chunk(cell(1)),
            Some(Some(NIGHT)),
            "{order:?}"
        );
        assert!(rig.across().is_ok() && rig.north().is_err(), "{order:?}");
        rig.streamer.set_layer_state(NIGHT, LayerState::Inactive);
        rig.run(12);
        assert_eq!(rig.lanes().cell_chunk(cell(1)), Some(None), "{order:?}");
        assert!(rig.across().is_ok() && rig.north().is_ok(), "{order:?}");
    }
}

#[test]
fn a_bad_payload_fails_its_cell_and_leaves_nothing() {
    let good = cook(cell(0), &[]).encode();
    let mut damaged = good.clone();
    damaged[0] = b'X';
    let mut newer = good.clone();
    newer[4] = 9;
    let cases: Vec<(CellId, Vec<u8>, &str)> = vec![
        (cell(0), damaged, "not a lane chunk"),
        (cell(1), good.clone(), "another cell"),
        (cell(2), good[..20].to_vec(), "ends early"),
        (cell(3), newer, "unknown version"),
    ];
    let payloads: Vec<Payload> = cases
        .iter()
        .map(|(c, bytes, _)| (*c, None, bytes.clone()))
        .collect();
    let mut rig = Rig::new(&payloads, PartitionRole::Client);
    rig.want(&[0, 1, 2, 3], true);
    for (c, _, why) in &cases {
        assert_eq!(rig.streamer.state(*c), CellState::Unloaded, "{c}");
        let failure = rig.streamer.failure(*c).unwrap_or_default();
        assert!(failure.contains(why), "{c}: {failure}");
    }
    assert!(rig
        .world
        .resource::<StreamedLaneGraph>()
        .is_none_or(|lanes| lanes.graph().lane_count() == 0 && lanes.cells().count() == 0));
}

#[test]
fn a_server_loads_lanes() {
    let mut rig = Rig::new(&base_world(), PartitionRole::Server);
    rig.want(&[0, 1, 2], true);
    assert_eq!(rig.streamer.state(cell(1)), CellState::Active);
    assert!(rig.across().is_ok());
    assert_eq!(rig.activation.counters().client_only_payloads, 0);
}

#[test]
fn the_middle_cell_needs_its_neighbours_to_cook_its_junction() {
    let layout = layout();
    let middle = cook(cell(1), &[]);
    // Cooked from its own road data alone, the junction's west arm has no lanes: no curve
    // starts or ends on the avenue west of the junction.
    let alone = cook_lane_cell(
        roads(&[])
            .iter()
            .find(|c| c.chunk == layout.chunk_key(cell(1)))
            .unwrap(),
        &[],
        &LaneSettings::default(),
    )
    .unwrap();
    let west_arm = |chunk: &LaneChunk| {
        chunk
            .connectors
            .iter()
            .filter(|c| {
                (c.from.road == AVENUE && c.from_s_m <= 60.0)
                    || (c.to.road == AVENUE && c.to_s_m <= 60.0)
            })
            .count()
    };
    assert!(west_arm(&middle) > 0);
    assert_eq!(west_arm(&alone), 0);
    assert!(alone.connectors.len() < middle.connectors.len());
    // Cooked with the cells around it, it is the whole-world cook's chunk for the cell.
    let whole = euc_nav_build::cook_lane_chunks(&roads(&[]), &LaneSettings::default()).unwrap();
    for dx in 0..3 {
        let want = whole
            .iter()
            .find(|c| c.key == layout.chunk_key(cell(dx)))
            .unwrap();
        assert_eq!(cook(cell(dx), &[]).encode(), want.encode(), "cell {dx}");
    }
    // And cooking a cell twice gives the same bytes.
    assert_eq!(
        cook(cell(1), &[AVENUE]).encode(),
        cook(cell(1), &[AVENUE]).encode()
    );
}
