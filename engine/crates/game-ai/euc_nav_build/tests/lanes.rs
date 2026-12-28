//! Lane graphs (NAV-06) on a generated two-cell city block: a four-way junction and a T
//! junction on a four-lane avenue with a bus lane and a sidewalk, a two-lane cross street and a
//! two-lane side street. The block is built here in the shape terrain's road cook writes (each
//! lane's run through a cell, junction arms by road distance); no game data is used.

use std::fmt::Write as _;
use std::path::Path;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const CELL_A: LaneChunkKey = LaneChunkKey(0xA);
const CELL_B: LaneChunkKey = LaneChunkKey(0xB);
const AVENUE: u32 = 1;
const CROSS: u32 = 2;
const SIDE: u32 = 3;
const J_FOUR: u32 = 0;
const J_T: u32 = 1;
const R: f32 = 14.0;

fn origin(cell: LaneChunkKey) -> WorldPos {
    let x = if cell == CELL_A { 64.0 } else { 192.0 };
    WorldPos(DVec3::new(x, 0.0, 64.0))
}

struct LaneSpec {
    offset_m: f32,
    width_m: f32,
    travel: LaneTravel,
    kind: LaneKind,
    speed_mps: f32,
}

fn car(offset_m: f32, travel: LaneTravel) -> LaneSpec {
    LaneSpec {
        offset_m,
        width_m: 3.5,
        travel,
        kind: LaneKind::Car,
        speed_mps: 13.9,
    }
}

/// A straight road from `a` to `b` (world x, z), drawn that way, whose distance starts at
/// `s0`; its lanes over `[s_from, s_to]` cut at x = 128 into the two cells.
fn runs(
    road: u32,
    a: (f32, f32),
    b: (f32, f32),
    s0: f32,
    span: (f32, f32),
    lanes: &[LaneSpec],
    out: &mut [LaneCellInput],
) {
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let dir = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let right = (-dir.1, dir.0);
    let at = |s: f32| (a.0 + dir.0 * (s - s0), a.1 + dir.1 * (s - s0));
    // Cuts every 8 m, plus the span's ends and the cell edge.
    let mut cuts = vec![span.0];
    let mut s = (span.0 / 8.0).floor() * 8.0 + 8.0;
    while s < span.1 {
        cuts.push(s);
        s += 8.0;
    }
    cuts.push(span.1);
    let edge_s = if dir.0.abs() > 0.5 {
        Some(s0 + (128.0 - a.0) / dir.0)
    } else {
        None
    };
    if let Some(e) = edge_s.filter(|e| *e > span.0 && *e < span.1) {
        cuts.push(e);
    }
    cuts.sort_by(f32::total_cmp);
    cuts.dedup();
    let cell_of = |s: f32| if at(s).0 < 128.0 { CELL_A } else { CELL_B };
    let mut start = 0;
    while start + 1 < cuts.len() {
        let cell = cell_of((cuts[start] + cuts[start + 1]) * 0.5);
        let mut end = start + 1;
        while end + 1 < cuts.len() && cell_of((cuts[end] + cuts[end + 1]) * 0.5) == cell {
            end += 1;
        }
        let o = origin(cell);
        let input = out.iter_mut().find(|c| c.chunk == cell).unwrap();
        for (index, lane) in lanes.iter().enumerate() {
            let points = cuts[start..=end]
                .iter()
                .map(|s| {
                    let (x, z) = at(*s);
                    let (x, z) = (x + right.0 * lane.offset_m, z + right.1 * lane.offset_m);
                    Vec3::new(x - o.0.x as f32, 0.0, z - o.0.z as f32)
                })
                .collect();
            input.runs.push(LaneRunInput {
                road,
                lane: index as u8,
                kind: lane.kind,
                travel: lane.travel,
                width_m: lane.width_m,
                speed_limit_mps: lane.speed_mps,
                s_start_m: cuts[start],
                s_end_m: cuts[end],
                points,
            });
        }
        start = end;
    }
}

fn block() -> Vec<LaneCellInput> {
    let mut cells: Vec<LaneCellInput> = [CELL_A, CELL_B]
        .into_iter()
        .map(|chunk| LaneCellInput {
            chunk,
            origin: origin(chunk),
            runs: Vec::new(),
            junctions: Vec::new(),
        })
        .collect();
    use LaneTravel::*;
    let avenue = [
        car(-5.25, Backward),
        car(-1.75, Backward),
        car(1.75, Forward),
        car(5.25, Forward),
        LaneSpec {
            offset_m: 8.75,
            width_m: 3.5,
            travel: Forward,
            kind: LaneKind::Bus,
            speed_mps: 11.0,
        },
        LaneSpec {
            offset_m: 11.5,
            width_m: 2.0,
            travel: Both,
            kind: LaneKind::Sidewalk,
            speed_mps: 0.0,
        },
    ];
    let two = [car(-1.75, Backward), car(1.75, Forward)];
    // The avenue runs east along z = 64 through both junctions.
    for span in [(0.0, 64.0 - R), (64.0 + R, 192.0 - R), (192.0 + R, 256.0)] {
        runs(
            AVENUE,
            (0.0, 64.0),
            (256.0, 64.0),
            0.0,
            span,
            &avenue,
            &mut cells,
        );
    }
    // The cross street runs south to north along x = 64.
    for span in [(0.0, 64.0 - R), (64.0 + R, 128.0)] {
        runs(
            CROSS,
            (64.0, 0.0),
            (64.0, 128.0),
            0.0,
            span,
            &two,
            &mut cells,
        );
    }
    // The side street leaves the T junction to the north.
    runs(
        SIDE,
        (192.0, 64.0),
        (192.0, 128.0),
        0.0,
        (R, 64.0),
        &two,
        &mut cells,
    );
    let arm = |road, s_m| JunctionArmInput { road, s_m };
    cells[0].junctions.push(JunctionInput {
        id: J_FOUR,
        pos: Vec3::ZERO,
        radius_m: R,
        arms: vec![
            arm(AVENUE, 64.0 - R),
            arm(CROSS, 64.0 - R),
            arm(AVENUE, 64.0 + R),
            arm(CROSS, 64.0 + R),
        ],
    });
    cells[1].junctions.push(JunctionInput {
        id: J_T,
        pos: Vec3::ZERO,
        radius_m: R,
        arms: vec![arm(AVENUE, 192.0 - R), arm(AVENUE, 192.0 + R), arm(SIDE, R)],
    });
    cells
}

fn cook() -> Vec<LaneChunk> {
    cook_lane_chunks(&block(), &LaneSettings::default()).unwrap()
}

fn graph() -> LaneGraph {
    let mut g = LaneGraph::new(LaneSettings::default());
    for c in cook() {
        g.insert_chunk(c).unwrap();
    }
    g
}

/// The loaded lane with this key entered at `s_entry_m`.
fn lane(g: &LaneGraph, road: u32, index: u8, reverse: bool, s_entry_m: f32) -> LaneId {
    g.lanes()
        .find(|(_, l)| {
            l.key()
                == LaneKey {
                    road,
                    lane: index,
                    reverse,
                }
                && (l.s_entry_m() - s_entry_m).abs() < 0.01
        })
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("no lane {road}.{index} {reverse} at {s_entry_m}"))
}

fn key_text(k: LaneKey) -> String {
    format!(
        "r{}.{}{}",
        k.road,
        k.lane,
        if k.reverse { "b" } else { "f" }
    )
}

fn golden_text(chunks: &[LaneChunk]) -> String {
    let mut t = String::new();
    for c in chunks {
        let o = c.origin.0;
        writeln!(t, "chunk {:#x} origin ({}, {}, {})", c.key.0, o.x, o.y, o.z).unwrap();
        for (i, l) in c.lanes.iter().enumerate() {
            let len: f32 = l.points.windows(2).map(|w| (w[1] - w[0]).length()).sum();
            let side = |s: Option<u16>| s.map_or("-".to_string(), |s| s.to_string());
            writeln!(
                t,
                "  lane {i} {} {:?} w {:.2} v {:.1} s {:.2} -> {:.2} len {:.2} points {} left {} right {}",
                key_text(l.key),
                l.kind,
                l.width_m,
                l.speed_limit_mps,
                l.s_entry_m,
                l.s_exit_m,
                len,
                l.points.len(),
                side(l.left),
                side(l.right),
            )
            .unwrap();
        }
        for x in &c.connectors {
            let len: f32 = x.points.windows(2).map(|w| (w[1] - w[0]).length()).sum();
            writeln!(
                t,
                "  connector j{} arm {} {} @ {:.2} -> {} @ {:.2} radius {:.2} len {:.2} points {}",
                x.junction.0,
                x.arm_in,
                key_text(x.from),
                x.from_s_m,
                key_text(x.to),
                x.to_s_m,
                x.min_radius_m,
                len,
                x.points.len(),
            )
            .unwrap();
        }
        for j in &c.junctions {
            writeln!(
                t,
                "  junction {} at ({:.2}, {:.2}, {:.2}) radius {:.2} signals {:?}",
                j.id.0, j.pos.x, j.pos.y, j.pos.z, j.radius_m, j.signal_arms
            )
            .unwrap();
        }
    }
    t
}

#[test]
fn the_block_matches_its_golden() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/lane_block.txt");
    let now = golden_text(&cook());
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        kept == now,
        "the cooked lane block changed. Review the change and run this test with EUC_BLESS=1 \
         to rewrite tests/golden/lane_block.txt"
    );
}

#[test]
fn the_block_is_wired_as_drawn() {
    let chunks = cook();
    assert_eq!(chunks.len(), 2);
    let all = |f: &dyn Fn(&ChunkConnector) -> bool| {
        chunks
            .iter()
            .flat_map(|c| &c.connectors)
            .filter(|c| f(c))
            .count()
    };
    // Sidewalks get no connectors; buses join the car lanes.
    assert_eq!(all(&|c| c.from.lane == 5 && c.from.road == AVENUE), 0);
    assert!(all(&|c| c.from.lane == 4 && c.from.road == AVENUE) > 0);
    // No U-turns by default.
    assert_eq!(
        all(&|c| c.from.road == c.to.road
            && c.from.reverse != c.to.reverse
            && (c.from_s_m - c.to_s_m).abs() < 0.01),
        0
    );
    // Every arm with a lane arriving has a signal slot: all four at the crossing, all three at
    // the T.
    assert_eq!(chunks[0].junctions[0].signal_arms, vec![0, 1, 2, 3]);
    assert_eq!(chunks[1].junctions[0].signal_arms, vec![0, 1, 2]);
    // The avenue's eastbound car lanes and bus lane may change into their neighbours.
    let a = &chunks[0];
    let find = |lane: u8, reverse: bool| {
        a.lanes
            .iter()
            .position(|l| {
                l.key
                    == LaneKey {
                        road: AVENUE,
                        lane,
                        reverse,
                    }
                    && l.s_entry_m == 0.0
            })
            .unwrap() as u16
    };
    let (l2, l3, l4) = (find(2, false), find(3, false), find(4, false));
    assert_eq!(a.lanes[usize::from(l2)].right, Some(l3));
    assert_eq!(a.lanes[usize::from(l3)].left, Some(l2));
    assert_eq!(a.lanes[usize::from(l3)].right, Some(l4));
    assert_eq!(a.lanes[usize::from(l2)].left, None);
    // Lanes the other way are not neighbours of these.
    assert!(a.lanes[usize::from(l2)].left.is_none());
    // No two connectors of one arm joining one kind cross (NAV-19).
    assert_eq!(crossing_connectors(&chunks), vec![]);
}

/// The kind of every lane in `chunks`, by key and entry distance in centimetres.
fn kinds_of(chunks: &[LaneChunk]) -> Vec<(LaneKey, i64, LaneKind)> {
    chunks
        .iter()
        .flat_map(|c| &c.lanes)
        .map(|l| (l.key, (l.s_entry_m * 100.0).round() as i64, l.kind))
        .collect()
}

/// The connectors that leave a bus or bike lane for a lane of another kind (NAV-19), as
/// (chunk index, connector index).
fn fallback_connectors(chunks: &[LaneChunk]) -> Vec<(usize, usize)> {
    let kinds = kinds_of(chunks);
    let kind = |k: LaneKey, s_m: f32| {
        let s = (s_m * 100.0).round() as i64;
        kinds
            .iter()
            .find(|(key, at, _)| *key == k && (at - s).abs() <= 5)
            .map(|(_, _, kind)| *kind)
    };
    let mut out = Vec::new();
    for (ci, c) in chunks.iter().enumerate() {
        for (xi, x) in c.connectors.iter().enumerate() {
            // A connector leaves its lane at the lane's exit; the lane is found by its key.
            let from = c
                .lanes
                .iter()
                .find(|l| l.key == x.from && (l.s_exit_m - x.from_s_m).abs() < 0.01);
            let from = from.map(|l| l.kind);
            let to = kind(x.to, x.to_s_m);
            if matches!(from, Some(LaneKind::Bus | LaneKind::Bike)) && to.is_some() && from != to {
                out.push((ci, xi));
            }
        }
    }
    out
}

/// Every crossing of a fallback connector with any other connector of its arm: the check of
/// `crossing_connectors` with every lane counted as one kind.
fn fallback_crossings(chunks: &[LaneChunk]) -> Vec<ConnectorCrossing> {
    let fallback = fallback_connectors(chunks);
    let mut one_kind = chunks.to_vec();
    for c in &mut one_kind {
        for l in &mut c.lanes {
            l.kind = LaneKind::Car;
        }
    }
    crossing_connectors(&one_kind)
        .into_iter()
        .filter(|x| {
            let ci = chunks.iter().position(|c| c.key == x.chunk).unwrap();
            fallback.contains(&(ci, x.a)) || fallback.contains(&(ci, x.b))
        })
        .collect()
}

#[test]
fn a_fallback_bus_lane_turns_only_from_its_own_side() {
    let chunks = cook();
    let from_bus_to = |road: u32, lane: u8, reverse: bool| {
        chunks[0]
            .connectors
            .iter()
            .filter(|x| {
                x.junction == JunctionId(J_FOUR)
                    && x.arm_in == 0
                    && x.from
                        == LaneKey {
                            road: AVENUE,
                            lane: 4,
                            reverse: false,
                        }
                    && x.to
                        == LaneKey {
                            road,
                            lane,
                            reverse,
                        }
            })
            .count()
    };
    // The kerbside bus lane joins the car lanes of the cross street. Ranked with the avenue's
    // car lanes, it is the rightmost: it turns right, and the left turn is the inside car
    // lane's alone.
    assert_eq!(from_bus_to(CROSS, 0, true), 0, "the bus lane turns left");
    assert_eq!(from_bus_to(CROSS, 1, false), 1, "the bus lane turns right");
    assert_eq!(from_bus_to(AVENUE, 4, false), 1, "the bus lane goes on");
    // The car lanes keep their turns.
    let car_turns = chunks[0]
        .connectors
        .iter()
        .filter(|x| x.junction == JunctionId(J_FOUR) && x.arm_in == 0 && x.to.road == CROSS)
        .filter(|x| x.from.lane == 2 || x.from.lane == 3)
        .count();
    assert_eq!(car_turns, 2);
    assert!(!fallback_connectors(&chunks).is_empty());
}

#[test]
fn no_connector_crosses_another_it_should_not() {
    for u_turns in [false, true] {
        let settings = LaneSettings {
            u_turns,
            ..LaneSettings::default()
        };
        let chunks = cook_lane_chunks(&block(), &settings).unwrap();
        // Connectors joining one kind never cross; a fallback lane counts with the car lanes.
        assert_eq!(crossing_connectors(&chunks), vec![], "u-turns {u_turns}");
        // A fallback connector crosses no connector of its arm, of any kind.
        assert_eq!(fallback_crossings(&chunks), vec![], "u-turns {u_turns}");
    }
    // The left turn the cook gave the bus lane before NAV-19 is caught: a chord from the bus
    // lane's mouth to the cross street's southbound lane crosses the car lanes' straight-on
    // connectors.
    let mut chunks = cook();
    let a = &mut chunks[0];
    let bus = LaneKey {
        road: AVENUE,
        lane: 4,
        reverse: false,
    };
    let south = LaneKey {
        road: CROSS,
        lane: 0,
        reverse: true,
    };
    let start = a
        .lanes
        .iter()
        .find(|l| l.key == bus && (l.s_exit_m - (64.0 - R)).abs() < 0.01)
        .map(|l| *l.points.last().unwrap())
        .unwrap();
    let end = a
        .lanes
        .iter()
        .find(|l| l.key == south && (l.s_entry_m - (64.0 - R)).abs() < 0.01)
        .map(|l| l.points[0])
        .unwrap();
    a.connectors.push(ChunkConnector {
        from: bus,
        from_s_m: 64.0 - R,
        to: south,
        to_s_m: 64.0 - R,
        junction: JunctionId(J_FOUR),
        arm_in: 0,
        min_radius_m: 10.0,
        points: vec![start, end],
    });
    let added = a.connectors.len() - 1;
    let caught = crossing_connectors(&chunks);
    assert!(
        caught.iter().filter(|x| x.b == added).count() >= 2,
        "{caught:?}"
    );
    assert!(!fallback_crossings(&chunks).is_empty());
}

/// A Y in cell A: a stem from the east forks into two branches 20 degrees apart to the west,
/// every road two lanes each way, the junction at (64, 64) with its arms 42 m out.
fn fork() -> Vec<LaneCellInput> {
    const STEM: u32 = 10;
    const NORTH: u32 = 11;
    const SOUTH: u32 = 12;
    const MOUTH: f32 = 42.0;
    let mut cells = vec![LaneCellInput {
        chunk: CELL_A,
        origin: origin(CELL_A),
        runs: Vec::new(),
        junctions: Vec::new(),
    }];
    use LaneTravel::*;
    let four = [
        car(-5.25, Backward),
        car(-1.75, Backward),
        car(1.75, Forward),
        car(5.25, Forward),
    ];
    // Each road is drawn out of the junction.
    let (c, s) = (
        60.0 * 10f32.to_radians().cos(),
        60.0 * 10f32.to_radians().sin(),
    );
    for (road, end) in [
        (STEM, (124.0, 64.0)),
        (NORTH, (64.0 - c, 64.0 + s)),
        (SOUTH, (64.0 - c, 64.0 - s)),
    ] {
        runs(
            road,
            (64.0, 64.0),
            end,
            0.0,
            (MOUTH, 60.0),
            &four,
            &mut cells,
        );
    }
    let arm = |road| JunctionArmInput { road, s_m: MOUTH };
    cells[0].junctions.push(JunctionInput {
        id: 7,
        pos: Vec3::ZERO,
        radius_m: MOUTH,
        arms: vec![arm(STEM), arm(NORTH), arm(SOUTH)],
    });
    cells
}

/// TERR-32: where a road forks into two arms close together, its lanes split between them, so
/// the left lanes take the left branch and the right lanes the right one; and a near U-turn
/// into the branch on its right is made from the rightmost lane. Before, every stem lane went
/// down both branches and the hairpin left from the leftmost lane, and both crossed.
#[test]
fn a_fork_splits_its_lanes_and_a_hairpin_turns_from_its_own_side() {
    for u_turns in [false, true] {
        let settings = LaneSettings {
            u_turns,
            ..LaneSettings::default()
        };
        let chunks = cook_lane_chunks(&fork(), &settings).unwrap();
        assert_eq!(crossing_connectors(&chunks), vec![], "u-turns {u_turns}");
        let connectors = &chunks[0].connectors;
        // The stem's two lanes towards the fork (lanes 0 and 1, against the way the stem is
        // drawn) take one branch each, and not the same one.
        let from_stem = |lane: u8| -> Vec<u32> {
            let mut to: Vec<u32> = connectors
                .iter()
                .filter(|x| x.from.road == 10 && x.from.lane == lane && x.to.road != 10)
                .map(|x| x.to.road)
                .collect();
            to.dedup();
            to
        };
        let (outer, inner) = (from_stem(0), from_stem(1));
        assert_eq!(outer.len(), 1, "{outer:?}");
        assert_eq!(inner.len(), 1, "{inner:?}");
        assert_ne!(outer, inner);
        // The hairpins between the branches: each from one lane, the one on its own side.
        for (from, to) in [(11, 12), (12, 11)] {
            let lanes: Vec<u8> = connectors
                .iter()
                .filter(|x| x.from.road == from && x.to.road == to)
                .map(|x| x.from.lane)
                .collect();
            assert_eq!(lanes.len(), 1, "{from} -> {to}: {lanes:?}");
        }
    }
}

/// A seeded shuffle, so the test needs no RNG crate.
fn shuffle<T>(v: &mut [T], seed: &mut u64) {
    for i in (1..v.len()).rev() {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let j = ((*seed >> 33) as usize) % (i + 1);
        v.swap(i, j);
    }
}

#[test]
fn the_cook_is_identical_for_any_input_order() {
    let want: Vec<Vec<u8>> = cook().iter().map(LaneChunk::encode).collect();
    let mut seed = 7u64;
    for _ in 0..5 {
        let mut cells = block();
        shuffle(&mut cells, &mut seed);
        for c in &mut cells {
            shuffle(&mut c.runs, &mut seed);
            shuffle(&mut c.junctions, &mut seed);
        }
        let got: Vec<Vec<u8>> = cook_lane_chunks(&cells, &LaneSettings::default())
            .unwrap()
            .iter()
            .map(LaneChunk::encode)
            .collect();
        assert_eq!(got, want);
    }
}

#[test]
fn each_cell_cooked_with_its_neighbours_is_the_whole_cook() {
    let cells = block();
    let settings = LaneSettings::default();
    let whole = cook();
    for (i, cell) in cells.iter().enumerate() {
        let around: Vec<LaneCellInput> = cells
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, c)| c.clone())
            .collect();
        let chunk = cook_lane_cell(cell, &around, &settings).unwrap();
        let want = whole.iter().find(|c| c.key == cell.chunk).unwrap();
        assert_eq!(chunk.encode(), want.encode(), "{:#x}", cell.chunk.0);
    }
    // The cell itself among the cells around it is a cell given twice.
    assert!(cook_lane_cell(&cells[0], &cells, &settings).is_err());
}

#[test]
fn chunks_round_trip_through_mlane() {
    for c in cook() {
        assert_eq!(LaneChunk::decode(&c.encode()).unwrap(), c);
    }
}

#[test]
fn bad_input_is_refused_with_its_cell() {
    let mut cells = block();
    cells.push(cells[0].clone());
    assert!(cook_lane_chunks(&cells, &LaneSettings::default()).is_err());
    let mut cells = block();
    cells[1].runs[0].width_m = 0.0;
    assert!(cook_lane_chunks(&cells, &LaneSettings::default()).is_err());
    let mut cells = block();
    cells[0].runs[0].points.truncate(1);
    assert!(cook_lane_chunks(&cells, &LaneSettings::default()).is_err());
}

fn cars() -> LaneCost {
    LaneCost::default()
}

#[test]
fn a_route_turns_through_the_junction_and_changes_lane_to_do_it() {
    let g = graph();
    // Eastbound on the inner lane from the avenue's west end to the outer lane at its east
    // end: through both junctions, across the cell edge, and one lane change.
    let from = lane(&g, AVENUE, 2, false, 0.0);
    let to = lane(&g, AVENUE, 3, false, 192.0 + R);
    let route = g.route((from, 1.0), (to, 40.0), &cars()).unwrap();
    let vias: Vec<RouteVia> = route.steps.iter().map(|s| s.via).collect();
    assert_eq!(
        vias.iter()
            .filter(|v| matches!(v, RouteVia::Junction { .. }))
            .count(),
        2
    );
    assert_eq!(vias.iter().filter(|v| **v == RouteVia::Change).count(), 1);
    assert!(vias.contains(&RouteVia::Continue));
    assert!((route.length_m - 245.0).abs() < 2.0, "{}", route.length_m);
    assert_eq!(route.signals.len(), 2);
    // Turning north at the crossing is a turn to the outside, made from the outer car lane:
    // the route changes into it first.
    let north = lane(&g, CROSS, 1, false, 64.0 + R);
    let turn = g.route((from, 1.0), (north, 30.0), &cars()).unwrap();
    assert_eq!(turn.steps.len(), 3, "{:?}", turn.steps);
    assert_eq!(turn.steps[1].via, RouteVia::Change);
    let outer = turn.steps[1].lane;
    assert_eq!(g.lane(outer).unwrap().key().lane, 3);
    let RouteVia::Junction { junction, signal } = turn.steps[2].via else {
        panic!("{:?}", turn.steps)
    };
    assert_eq!(junction, JunctionId(J_FOUR));
    assert_eq!(g.signal_slot(junction, outer), Some(signal));
    assert_eq!(g.signal_slot(JunctionId(J_T), outer), None);
    // Turning south, to the inside, is made from the inner lane with no change.
    let south = lane(&g, CROSS, 0, true, 64.0 - R);
    let inside = g.route((from, 1.0), (south, 30.0), &cars()).unwrap();
    assert_eq!(inside.steps.len(), 2, "{:?}", inside.steps);
    // The westbound lanes never join the eastbound ones but through a U-turn, which is off.
    let west = lane(&g, AVENUE, 1, true, 64.0 - R);
    assert_eq!(
        g.route((from, 1.0), (west, 10.0), &cars()),
        Err(NavError::NoLaneRoute)
    );
}

#[test]
fn routes_respect_kinds_width_and_turn_radius() {
    let g = graph();
    let bus_west = lane(&g, AVENUE, 4, false, 0.0);
    let bus_east = lane(&g, AVENUE, 4, false, 192.0 + R);
    assert_eq!(
        g.route((bus_west, 1.0), (bus_east, 10.0), &cars()),
        Err(NavError::NoLaneRoute)
    );
    let buses = LaneCost {
        kinds: LaneKindMask::of(LaneKind::Bus).with(LaneKind::Car),
        ..cars()
    };
    assert!(g.route((bus_west, 1.0), (bus_east, 10.0), &buses).is_ok());
    // A car route never enters the bus lane.
    let from = lane(&g, AVENUE, 2, false, 0.0);
    let to = lane(&g, AVENUE, 3, false, 192.0 + R);
    let route = g.route((from, 1.0), (to, 40.0), &cars()).unwrap();
    assert!(route
        .lanes()
        .all(|id| g.lane(id).unwrap().kind() == LaneKind::Car));
    // Too wide for every lane.
    let wide = LaneCost {
        width_m: 4.0,
        ..cars()
    };
    assert_eq!(
        g.route((from, 1.0), (to, 40.0), &wide),
        Err(NavError::NoLaneRoute)
    );
    // A turning circle larger than the corner allows straight on but not the turn.
    let stiff = LaneCost {
        min_turn_radius_m: 100.0,
        ..cars()
    };
    let north = lane(&g, CROSS, 1, false, 64.0 + R);
    assert!(g.route((from, 1.0), (north, 30.0), &cars()).is_ok());
    assert_eq!(
        g.route((from, 1.0), (north, 30.0), &stiff),
        Err(NavError::NoLaneRoute)
    );
    assert!(g.route((from, 1.0), (to, 40.0), &stiff).is_ok());
}

#[test]
fn a_red_signal_or_congestion_reroutes_or_costs() {
    let mut g = graph();
    let from = lane(&g, AVENUE, 2, false, 0.0);
    let to = lane(&g, AVENUE, 3, false, 192.0 + R);
    let base = g.route((from, 1.0), (to, 40.0), &cars()).unwrap();
    // Jam every lane the plain route drives but its first and last: the route changes lane
    // somewhere else and keeps clear of them.
    let used: Vec<LaneId> = base.lanes().filter(|id| *id != from && *id != to).collect();
    assert!(used.len() >= 3);
    for id in &used {
        g.set_congestion(*id, 60.0);
    }
    let jammed = g.route((from, 1.0), (to, 40.0), &cars()).unwrap();
    assert!(
        jammed.lanes().all(|id| !used.contains(&id)),
        "{:?}",
        jammed.steps
    );
    assert_eq!(
        jammed
            .steps
            .iter()
            .filter(|s| s.via == RouteVia::Change)
            .count(),
        1
    );
    assert_ne!(
        jammed.steps.iter().position(|s| s.via == RouteVia::Change),
        base.steps.iter().position(|s| s.via == RouteVia::Change)
    );
    assert!(jammed.cost_s < base.cost_s + 60.0);
    // A red light at the crossing's west arm costs the signal weight; amber costs nothing.
    let slot = g.signal_slot(JunctionId(J_FOUR), from).unwrap();
    let weighed = LaneCost {
        signal_weight: 100.0,
        ..cars()
    };
    let green = g.route((from, 1.0), (to, 40.0), &weighed).unwrap();
    assert_eq!(green.cost_s, jammed.cost_s);
    g.set_signal_state(slot, SignalState::Red);
    assert_eq!(g.signal_state(slot), SignalState::Red);
    let red = g.route((from, 1.0), (to, 40.0), &weighed).unwrap();
    assert!((red.cost_s - green.cost_s - 100.0).abs() < 0.01);
    g.set_signal_state(slot, SignalState::Amber);
    let amber = g.route((from, 1.0), (to, 40.0), &weighed).unwrap();
    assert_eq!(amber.cost_s, green.cost_s);
    // Writes to slots that do not exist are dropped.
    let nowhere = SignalSlotId {
        junction: JunctionId(99),
        arm: 0,
    };
    g.set_signal_state(nowhere, SignalState::Red);
    assert_eq!(g.signal_state(nowhere), SignalState::Off);
}

#[test]
fn cells_join_in_any_order_and_part_cleanly() {
    let chunks = cook();
    let mut g = LaneGraph::new(LaneSettings::default());
    g.insert_chunk(chunks[1].clone()).unwrap();
    g.insert_chunk(chunks[0].clone()).unwrap();
    let lanes = g.lane_count();
    let route_len = |g: &LaneGraph| {
        let from = lane(g, AVENUE, 2, false, 0.0);
        let to = lane(g, AVENUE, 3, false, 192.0 + R);
        g.route((from, 1.0), (to, 40.0), &cars())
            .map(|r| r.length_m)
    };
    let joined = route_len(&g).unwrap();
    assert_eq!(joined, route_len(&graph()).unwrap());
    // The run east of the crossing leaves cell A into cell B.
    let a_run = lane(&g, AVENUE, 2, false, 64.0 + R);
    let next = g.successors(a_run);
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].kind, ConnectorKind::Continue);
    assert_eq!(g.lane(next[0].to).unwrap().chunk(), CELL_B);
    // B goes: the lane east of the crossing ends at the edge, and B's ids stop resolving.
    let b_lane = next[0].to;
    assert!(g.remove_chunk(CELL_B));
    assert!(!g.remove_chunk(CELL_B));
    assert!(g.successors(a_run).is_empty());
    assert!(g.lane(b_lane).is_none());
    // Many trips in and out keep memory to what is loaded.
    for _ in 0..50 {
        g.insert_chunk(chunks[1].clone()).unwrap();
        g.remove_chunk(CELL_A);
        g.insert_chunk(chunks[0].clone()).unwrap();
        g.remove_chunk(CELL_B);
    }
    g.insert_chunk(chunks[1].clone()).unwrap();
    assert_eq!(g.lane_count(), lanes);
    assert_eq!(g.slot_count(), lanes);
    assert_eq!(route_len(&g).unwrap(), joined);
    // Replacing a chunk with itself keeps the graph as it was.
    g.insert_chunk(chunks[0].clone()).unwrap();
    assert_eq!(g.lane_count(), lanes);
    assert_eq!(route_len(&g).unwrap(), joined);
    // A chunk whose lanes another chunk already holds is refused, and nothing changes.
    let mut copy = chunks[0].clone();
    copy.key = LaneChunkKey(0xC);
    assert!(matches!(
        g.insert_chunk(copy),
        Err(NavError::BadLaneChunk(_))
    ));
    assert_eq!(g.lane_count(), lanes);
}

#[test]
fn stale_lane_ids_stop_resolving() {
    let chunks = cook();
    let mut g = graph();
    let id = lane(&g, AVENUE, 2, false, 0.0);
    let to = lane(&g, AVENUE, 3, false, 192.0 + R);
    g.remove_chunk(CELL_A);
    g.insert_chunk(chunks[0].clone()).unwrap();
    // The same slot may be reused, but the old id does not resolve.
    assert!(g.lane(id).is_none());
    assert_eq!(
        g.route((id, 1.0), (to, 40.0), &cars()),
        Err(NavError::StaleLane(id))
    );
    let fresh = lane(&g, AVENUE, 2, false, 0.0);
    assert_ne!(fresh, id);
    assert!(g.route((fresh, 1.0), (to, 40.0), &cars()).is_ok());
}

#[test]
fn nearest_lane_finds_the_lane_going_your_way() {
    let g = graph();
    // Just south of the avenue's centre at x = 20: the inner westbound lane is nearest, but
    // heading east picks the inner eastbound lane.
    let pos = WorldPos(DVec3::new(20.0, 0.0, 63.0));
    let (west, _) = g.nearest_lane(pos, Vec3::ZERO, LaneKindMask::ALL).unwrap();
    assert!(g.lane(west).unwrap().key().reverse);
    let (east, off) = g
        .nearest_lane(pos, Vec3::X, LaneKindMask::of(LaneKind::Car))
        .unwrap();
    let l = g.lane(east).unwrap();
    assert_eq!((l.key().lane, l.key().reverse), (2, false));
    assert!((off - 20.0).abs() < 0.01);
    assert_eq!(g.nearest_lane(pos, Vec3::X, LaneKindMask::NONE), None);
}

/// A kinematic bicycle driven by the follower: steer towards the target point along the arc
/// through it (pure pursuit), speed towards the target speed.
struct Car {
    pos: (f64, f64),
    heading: f64,
    speed: f64,
}

const DT: f64 = 1.0 / 30.0;
const MAX_CURVATURE: f64 = 1.0 / 4.5;
const ACCEL: f64 = 2.5;
const BRAKE: f64 = 5.0;

impl Car {
    fn at(&self) -> WorldPos {
        WorldPos(DVec3::new(self.pos.0, 0.0, self.pos.1))
    }

    fn step(&mut self, t: &LaneFollowTarget) {
        let (dx, dz) = (t.target.0.x - self.pos.0, t.target.0.z - self.pos.1);
        let dist = (dx * dx + dz * dz).sqrt();
        if dist > 1e-6 {
            let alpha = dz.atan2(dx) - self.heading;
            let alpha = alpha.sin().atan2(alpha.cos());
            let k = (2.0 * alpha.sin() / dist).clamp(-MAX_CURVATURE, MAX_CURVATURE);
            self.heading += self.speed * k * DT;
        }
        let want = f64::from(t.target_speed_mps);
        self.speed = if want > self.speed {
            (self.speed + ACCEL * DT).min(want)
        } else {
            (self.speed - BRAKE * DT).max(want)
        };
        self.pos.0 += self.speed * self.heading.cos() * DT;
        self.pos.1 += self.speed * self.heading.sin() * DT;
    }
}

#[test]
fn the_follower_drives_every_route_with_zero_lane_departures() {
    let g = graph();
    let car_lanes: Vec<(LaneId, &Lane)> = g
        .lanes()
        .filter(|(_, l)| l.kind() == LaneKind::Car)
        .collect();
    let has_pred = |id: LaneId| {
        g.lanes()
            .any(|(other, _)| g.successors(other).iter().any(|c| c.to == id))
    };
    let starts: Vec<LaneId> = car_lanes
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| !has_pred(*id))
        .collect();
    let ends: Vec<LaneId> = car_lanes
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| g.successors(*id).is_empty())
        .collect();
    assert!(
        starts.len() >= 6 && ends.len() >= 6,
        "{} {}",
        starts.len(),
        ends.len()
    );
    let mut driven = 0;
    let mut worst: f32 = 0.0;
    for &s in &starts {
        for &e in &ends {
            let Ok(route) = g.route((s, 0.5), (e, g.lane(e).unwrap().length_m() - 2.0), &cars())
            else {
                continue;
            };
            let first = route.points[0].pos;
            let next = route.points[1].pos;
            let mut car = Car {
                pos: (first.0.x, first.0.z),
                heading: (next.0.z - first.0.z).atan2(next.0.x - first.0.x),
                speed: 0.0,
            };
            let mut follower = LaneFollower::new();
            let limit = (f64::from(route.eta_s) * 4.0 + 30.0) / DT;
            let mut ticks = 0.0;
            loop {
                let t = follower.target(&g, &route, car.at(), car.speed as f32);
                worst = worst.max(t.cross_track_m.abs());
                assert!(
                    t.cross_track_m.abs() <= t.half_width_m,
                    "left the lane by {} m at {} m of {} m on route {:?}",
                    t.cross_track_m,
                    t.along_m,
                    route.length_m,
                    route.steps
                );
                if t.arrived && car.speed < 0.1 {
                    break;
                }
                car.step(&t);
                ticks += 1.0;
                assert!(
                    ticks < limit,
                    "did not arrive: {} of {} m",
                    t.along_m,
                    route.length_m
                );
            }
            driven += 1;
        }
    }
    assert!(driven >= 20, "only {driven} routes");
    // The worst deviation is well inside a lane.
    println!("{driven} routes, worst deviation {worst} m");
    assert!(worst < 1.0, "worst {worst}");
}

#[test]
fn a_write_reaches_only_a_loaded_junctions_slots() {
    let mut chunks = cook();
    let b = chunks.pop().unwrap();
    let a = chunks.pop().unwrap();
    let slot = |junction, arm| SignalSlotId {
        junction: JunctionId(junction),
        arm,
    };
    let four: Vec<SignalSlotId> = (0..4).map(|arm| slot(J_FOUR, arm)).collect();
    let three: Vec<SignalSlotId> = (0..3).map(|arm| slot(J_T, arm)).collect();
    let mut g = LaneGraph::new(LaneSettings::default());
    assert_eq!(g.signal_slots().count(), 0);
    g.insert_chunk(a).unwrap();
    assert_eq!(g.signal_slots().collect::<Vec<_>>(), four);

    // The T junction is not loaded, and the crossing has no arm 9: both writes are dropped.
    for lost in [slot(J_T, 1), slot(J_FOUR, 9)] {
        g.set_signal_state(lost, SignalState::Green);
        assert_eq!(g.signal_state(lost), SignalState::Off);
    }
    assert_eq!(g.signal_slots().collect::<Vec<_>>(), four);

    // With its chunk loaded the same write is read back, and only on its own slot.
    g.insert_chunk(b.clone()).unwrap();
    assert_eq!(
        g.signal_slots().collect::<Vec<_>>(),
        [four.clone(), three].concat()
    );
    assert_eq!(g.signal_state(slot(J_T, 1)), SignalState::Off);
    g.set_signal_state(slot(J_T, 1), SignalState::Green);
    assert_eq!(g.signal_state(slot(J_T, 1)), SignalState::Green);
    assert_eq!(g.signal_state(slot(J_T, 0)), SignalState::Off);

    // Gone with the chunk, and `Off` when it comes back.
    assert!(g.remove_chunk(CELL_B));
    assert_eq!(g.signal_slots().collect::<Vec<_>>(), four);
    assert_eq!(g.signal_state(slot(J_T, 1)), SignalState::Off);
    g.insert_chunk(b).unwrap();
    assert_eq!(g.signal_state(slot(J_T, 1)), SignalState::Off);
}

#[test]
fn the_revision_moves_with_the_chunks() {
    let chunks = cook();
    let mut g = LaneGraph::new(LaneSettings::default());
    let mut last = g.revision();
    let mut moved = |g: &LaneGraph| {
        let was = std::mem::replace(&mut last, g.revision());
        assert!(g.revision() >= was, "the revision went down");
        g.revision() > was
    };
    g.insert_chunk(chunks[0].clone()).unwrap();
    assert!(moved(&g), "a chunk came");
    g.insert_chunk(chunks[1].clone()).unwrap();
    assert!(moved(&g), "another came");
    g.insert_chunk(chunks[0].clone()).unwrap();
    assert!(moved(&g), "one was replaced");

    // Nothing that leaves the lanes as they are moves it.
    let slot = SignalSlotId {
        junction: JunctionId(J_FOUR),
        arm: 0,
    };
    g.set_signal_state(slot, SignalState::Red);
    assert!(!moved(&g), "a signal changed");
    let any = g.lanes().next().unwrap().0;
    g.set_congestion(any, 3.0);
    assert!(!moved(&g), "congestion changed");
    let mut refused = chunks[0].clone();
    refused.key = LaneChunkKey(0xC);
    assert!(g.insert_chunk(refused).is_err());
    assert!(!moved(&g), "a chunk was refused");
    assert!(!g.remove_chunk(LaneChunkKey(0xC)));
    assert!(!moved(&g), "a chunk that is not there was removed");

    assert!(g.remove_chunk(CELL_B));
    assert!(moved(&g), "a chunk went");
}

#[test]
fn a_connector_is_read_along_its_curve() {
    let mut g = graph();
    let (mut junction, mut continued) = (0, 0);
    let mut kept = None;
    for (id, from) in g.lanes() {
        for c in g.successors(id) {
            if c.kind == ConnectorKind::Continue {
                assert!(g.connector_at(c, 0.0).is_none());
                continued += 1;
                continue;
            }
            junction += 1;
            let to = g.lane(c.to).unwrap();
            let (start, out) = g.connector_at(c, 0.0).unwrap();
            let (end, into) = g.connector_at(c, c.length_m).unwrap();
            assert!(start.distance(from.point_at(from.length_m())) < 0.02);
            assert!(end.distance(to.point_at(0.0)) < 0.02);
            assert!(
                out.dot(from.direction_at(from.length_m())) > 0.95,
                "{out:?}"
            );
            assert!(into.dot(to.direction_at(0.0)) > 0.95, "{into:?}");
            // Half way is half way along the curve: the two halves add up to it.
            let (mid, _) = g.connector_at(c, c.length_m * 0.5).unwrap();
            let halves = start.distance(mid) + mid.distance(end);
            assert!(halves <= f64::from(c.length_m) + 0.02);
            // Past either end is the end.
            assert_eq!(g.connector_at(c, -5.0).unwrap().0, start);
            assert!(g.connector_at(c, 1.0e6).unwrap().0.distance(end) < 0.02);
            if from.chunk() == CELL_B {
                kept = Some(*c);
            }
        }
    }
    assert!(junction > 10 && continued > 0, "{junction} {continued}");
    // One kept from before its chunk went gives nothing.
    let kept = kept.unwrap();
    assert!(g.connector_at(&kept, 0.0).is_some());
    g.remove_chunk(CELL_B);
    assert!(g.connector_at(&kept, 0.0).is_none());
}

#[test]
fn nearest_lane_is_the_nearest() {
    let g = graph();
    let mut rng = euc_math::Rng::stream(5, euc_math::StreamId(1));
    let mut found = 0;
    for i in 0..2_000 {
        let (x, z) = (rng.f64() * 340.0 - 40.0, rng.f64() * 220.0 - 40.0);
        let pos = WorldPos(DVec3::new(x, rng.f64() * 6.0 - 3.0, z));
        let kinds = if i % 3 == 0 {
            LaneKindMask::ALL
        } else {
            LaneKindMask::of(LaneKind::Car)
        };
        let asked = g.nearest_lane(pos, Vec3::ZERO, kinds);
        // Every lane, by its own projection; the first of equals wins.
        let mut best: Option<(LaneId, f32, f32)> = None;
        for (id, lane) in g.lanes().filter(|(_, l)| kinds.contains(l.kind())) {
            let (offset, off) = lane.project(pos);
            if best.is_none_or(|b| off < b.2) {
                best = Some((id, offset, off));
            }
        }
        assert_eq!(asked, best.map(|(id, offset, _)| (id, offset)), "{pos:?}");

        // With a heading: the nearest place of the parts that go that way.
        let turn = rng.f32() * std::f32::consts::TAU;
        let heading = Vec3::new(turn.sin(), 0.0, turn.cos());
        let asked = g.nearest_lane(pos, heading, kinds);
        let mut best: Option<(LaneId, f32)> = None;
        for (id, lane) in g.lanes().filter(|(_, l)| kinds.contains(l.kind())) {
            let points: Vec<WorldPos> = lane.points().collect();
            for w in points.windows(2) {
                let along = w[1].relative_to(w[0]);
                if along.dot(heading) < 0.0 {
                    continue;
                }
                let to = pos.relative_to(w[0]);
                let t = (to.dot(along) / along.dot(along)).clamp(0.0, 1.0);
                let off = (to - along * t).length();
                if best.is_none_or(|b| off < b.1 - 1.0e-4) {
                    best = Some((id, off));
                }
            }
        }
        let (Some((id, offset)), Some((_, off))) = (asked, best) else {
            assert_eq!(asked.is_some(), best.is_some());
            continue;
        };
        let place = g.lane(id).unwrap().point_at(offset);
        assert!((place.distance(pos) - f64::from(off)).abs() < 1.0e-3);
        found += 1;
    }
    assert!(found > 1_900, "{found}");
}
