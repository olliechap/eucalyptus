//! Streets for the traffic tests and benches, cooked as terrain's road cook hands them over:
//! straight streets between junctions or open ends, each lane's run cut at the cell edges.
// Each test program uses some of it.
#![allow(dead_code)]

use std::collections::BTreeMap;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::{
    JunctionId, LaneChunk, LaneChunkKey, LaneGraph, LaneId, LaneKind, LaneKindMask, LaneSettings,
};
use euc_nav_build::{
    cook_lane_chunks, JunctionArmInput, JunctionInput, LaneCellInput, LaneRunInput, LaneTravel,
};

/// The side of a cell. Not a multiple of the grid's blocks, so streets are cut at many places.
pub const CELL_M: f32 = 160.0;
/// The limit of every street: 50 km/h.
pub const LIMIT_MPS: f32 = 13.9;
/// From a junction's centre to its lines.
pub const RADIUS_M: f32 = 14.0;

/// One lane each way.
pub const TWO_WAY: &[(f32, LaneTravel)] =
    &[(-1.75, LaneTravel::Backward), (1.75, LaneTravel::Forward)];
/// Two lanes each way.
pub const FOUR_LANES: &[(f32, LaneTravel)] = &[
    (-5.25, LaneTravel::Backward),
    (-1.75, LaneTravel::Backward),
    (1.75, LaneTravel::Forward),
    (5.25, LaneTravel::Forward),
];
/// The width of a parking lane beside a street.
pub const PARKING_M: f32 = 2.3;

/// One lane, one way.
pub const ONE_WAY: &[(f32, LaneTravel)] = &[(0.0, LaneTravel::Forward)];
/// Two lanes, one way.
pub const TWO_ONE_WAY: &[(f32, LaneTravel)] =
    &[(-1.75, LaneTravel::Forward), (1.75, LaneTravel::Forward)];

/// Three lanes, one way.
pub const THREE_ONE_WAY: &[(f32, LaneTravel)] = &[
    (-3.5, LaneTravel::Forward),
    (0.0, LaneTravel::Forward),
    (3.5, LaneTravel::Forward),
];

#[derive(Clone, Copy)]
pub enum End {
    /// At a junction's line.
    At(usize),
    Open(f32, f32),
}

struct Junction {
    x: f32,
    z: f32,
    radius_m: f32,
    arms: Vec<JunctionArmInput>,
}

#[derive(Default)]
pub struct Roads {
    cells: BTreeMap<u64, LaneCellInput>,
    junctions: Vec<Junction>,
    streets: u32,
    /// Each new street gets a parking lane on both sides, edge to edge with its outer lanes.
    pub parking: bool,
}

/// A lane of a street: how far right of its middle, which way, for what and how wide.
#[derive(Clone, Copy)]
pub struct Line(pub f32, pub LaneTravel, pub LaneKind, pub f32);

fn cell_of(x: f32, z: f32) -> (i32, i32) {
    ((x / CELL_M).floor() as i32, (z / CELL_M).floor() as i32)
}

/// The chunk that holds a place.
pub fn chunk_at(x: f32, z: f32) -> LaneChunkKey {
    let (i, j) = cell_of(x, z);
    LaneChunkKey(((i + 1_000) as u64) << 16 | (j + 1_000) as u64)
}

fn origin(x: f32, z: f32) -> WorldPos {
    let (i, j) = cell_of(x, z);
    let mid = |k: i32| f64::from((k as f32 + 0.5) * CELL_M);
    WorldPos(DVec3::new(mid(i), 0.0, mid(j)))
}

impl Roads {
    fn cell(&mut self, x: f32, z: f32) -> &mut LaneCellInput {
        let chunk = chunk_at(x, z);
        self.cells.entry(chunk.0).or_insert_with(|| LaneCellInput {
            chunk,
            origin: origin(x, z),
            runs: Vec::new(),
            junctions: Vec::new(),
        })
    }

    pub fn junction(&mut self, x: f32, z: f32) -> usize {
        self.junction_of(x, z, RADIUS_M)
    }

    /// A junction whose lines are `radius_m` from its centre.
    pub fn junction_of(&mut self, x: f32, z: f32, radius_m: f32) -> usize {
        self.junctions.push(Junction {
            x,
            z,
            radius_m,
            arms: Vec::new(),
        });
        self.junctions.len() - 1
    }

    pub fn street(&mut self, from: End, to: End, lanes: &[(f32, LaneTravel)]) {
        self.street_of(from, to, lanes, LIMIT_MPS);
    }

    /// A street with its own limit.
    pub fn street_of(&mut self, from: End, to: End, lanes: &[(f32, LaneTravel)], limit_mps: f32) {
        let car = |(offset, travel): &(f32, LaneTravel)| Line(*offset, *travel, LaneKind::Car, 3.5);
        let mut lines: Vec<Line> = lanes.iter().map(car).collect();
        if self.parking {
            for side in [1.0, -1.0] {
                let outer = lanes
                    .iter()
                    .max_by(|a, b| (a.0 * side).total_cmp(&(b.0 * side)));
                let (offset, travel) = outer.unwrap();
                let offset = offset + side * (3.5 + PARKING_M) / 2.0;
                lines.push(Line(offset, *travel, LaneKind::Parking, PARKING_M));
            }
        }
        self.lines(from, to, &lines, limit_mps);
    }

    /// A street with any lanes.
    pub fn lines(&mut self, from: End, to: End, lanes: &[Line], limit_mps: f32) {
        let road = self.streets;
        self.streets += 1;
        let place = |e: End| match e {
            End::At(j) => {
                let j = &self.junctions[j];
                (j.x, j.z, j.radius_m)
            }
            End::Open(x, z) => (x, z, 0.0),
        };
        let (a, b) = (place(from), place(to));
        let length = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let dir = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        let right = (-dir.1, dir.0);
        let at = |s: f32| (a.0 + dir.0 * s, a.1 + dir.1 * s);
        let (start, end) = (a.2, length - b.2);
        for (e, s_m) in [(from, start), (to, end)] {
            if let End::At(j) = e {
                self.junctions[j].arms.push(JunctionArmInput { road, s_m });
            }
        }
        // Cut where the middle of the street crosses a cell edge.
        let mut cuts = vec![start, end];
        for (o, d) in [(a.0, dir.0), (a.1, dir.1)] {
            if d.abs() > 1.0e-6 {
                let mut edges: Vec<f32> = (-200..200)
                    .map(|k| (k as f32 * CELL_M - o) / d)
                    .filter(|s| *s > start + 0.01 && *s < end - 0.01)
                    .collect();
                cuts.append(&mut edges);
            }
        }
        cuts.sort_by(f32::total_cmp);
        cuts.dedup();
        for w in cuts.windows(2) {
            let (s0, s1) = (w[0], w[1]);
            let mid = at((s0 + s1) * 0.5);
            let o = origin(mid.0, mid.1);
            let runs = lanes.iter().enumerate().map(|(index, lane)| {
                let Line(offset, travel, kind, width_m) = lane;
                let steps = ((s1 - s0) / 8.0).ceil().max(1.0) as u32;
                let points = (0..=steps)
                    .map(|k| {
                        let (x, z) = at(s0 + (s1 - s0) * k as f32 / steps as f32);
                        Vec3::new(
                            x + right.0 * offset - o.0.x as f32,
                            0.0,
                            z + right.1 * offset - o.0.z as f32,
                        )
                    })
                    .collect();
                LaneRunInput {
                    road,
                    lane: index as u8,
                    kind: *kind,
                    travel: *travel,
                    width_m: *width_m,
                    speed_limit_mps: limit_mps,
                    s_start_m: s0,
                    s_end_m: s1,
                    points,
                }
            });
            let runs: Vec<LaneRunInput> = runs.collect();
            self.cell(mid.0, mid.1).runs.extend(runs);
        }
    }

    /// A quarter turn to the right in one cell, from (0, `radius_m`) before `centre` heading
    /// along x, for lanes at these offsets from the middle of the road.
    pub fn bend(&mut self, centre: (f32, f32), radius_m: f32, lanes: &[(f32, LaneTravel)]) {
        let road = self.streets;
        self.streets += 1;
        let long_m = radius_m * std::f32::consts::FRAC_PI_2;
        let o = origin(centre.0, centre.1);
        let runs = lanes.iter().enumerate().map(|(index, (offset, travel))| {
            let points = (0..=96).map(|k| {
                let (sin, cos) = (std::f32::consts::FRAC_PI_2 * k as f32 / 96.0).sin_cos();
                let r = radius_m - offset;
                let (x, z) = (centre.0 + r * sin, centre.1 - r * cos);
                Vec3::new(x - o.0.x as f32, 0.0, z - o.0.z as f32)
            });
            LaneRunInput {
                road,
                lane: index as u8,
                kind: LaneKind::Car,
                travel: *travel,
                width_m: 3.5,
                speed_limit_mps: LIMIT_MPS,
                s_start_m: 0.0,
                s_end_m: long_m,
                points: points.collect(),
            }
        });
        let runs: Vec<LaneRunInput> = runs.collect();
        self.cell(centre.0, centre.1).runs.extend(runs);
    }

    pub fn chunks(mut self) -> Vec<LaneChunk> {
        for (id, j) in std::mem::take(&mut self.junctions).into_iter().enumerate() {
            let o = origin(j.x, j.z);
            let input = JunctionInput {
                id: id as u32,
                pos: Vec3::new(j.x - o.0.x as f32, 0.0, j.z - o.0.z as f32),
                radius_m: j.radius_m,
                arms: j.arms,
            };
            self.cell(j.x, j.z).junctions.push(input);
        }
        let cells: Vec<LaneCellInput> = self.cells.into_values().collect();
        cook_lane_chunks(&cells, &LaneSettings::default()).unwrap()
    }

    pub fn graph(self) -> LaneGraph {
        graph_of(self.chunks())
    }
}

pub fn graph_of(chunks: Vec<LaneChunk>) -> LaneGraph {
    let mut g = LaneGraph::new(LaneSettings::default());
    for c in chunks {
        g.insert_chunk(c).unwrap();
    }
    g
}

/// A closed grid of `side * side` junctions `block` apart, with no open ends. Every other
/// street that runs along x has two lanes each way, but not the last: where such a street only
/// turns a corner, one of its lanes leads nowhere.
pub fn grid(side: usize, block: f32) -> Roads {
    long_grid(side, side, block)
}

/// As [`grid`], `along` junctions along x by `side` along z.
pub fn long_grid(along: usize, side: usize, block: f32) -> Roads {
    grid_on(Roads::default(), along, side, block)
}

/// As [`long_grid`], with cars parked along every street.
pub fn parked_grid(along: usize, side: usize, block: f32) -> Roads {
    let roads = Roads {
        parking: true,
        ..Roads::default()
    };
    grid_on(roads, along, side, block)
}

fn grid_on(roads: Roads, along: usize, side: usize, block: f32) -> Roads {
    grid_of(roads, along, side, block, |j| {
        let lanes = if j % 2 == 1 && j + 1 < side {
            FOUR_LANES
        } else {
            TWO_WAY
        };
        (lanes, TWO_WAY)
    })
}

/// As [`grid`], with two lanes each way in every street along x and one in those along z: at the
/// corners a lane leads nowhere, and at the sides two lanes turn into one.
pub fn wide_grid(side: usize, block: f32) -> Roads {
    let roads = Roads::default();
    grid_of(roads, side, side, block, |_| (FOUR_LANES, TWO_WAY))
}

/// Lanes of a street: how far right of its middle, and which way.
pub type Lanes = &'static [(f32, LaneTravel)];

/// `lanes` gives the lanes along x and along z from the junctions of a row.
fn grid_of(
    mut r: Roads,
    along: usize,
    side: usize,
    block: f32,
    lanes: impl Fn(usize) -> (Lanes, Lanes),
) -> Roads {
    for j in 0..side {
        for i in 0..along {
            r.junction(i as f32 * block, j as f32 * block);
        }
    }
    for j in 0..side {
        for i in 0..along {
            let at = j * along + i;
            if i + 1 < along {
                r.street(End::At(at), End::At(at + 1), lanes(j).0);
            }
            if j + 1 < side {
                r.street(End::At(at), End::At(at + along), lanes(j).1);
            }
        }
    }
    r
}

/// Four arms of `reach` metres, one lane each way, round junction 0 at the origin.
pub fn cross(reach: f32) -> Roads {
    cross_of(reach, RADIUS_M)
}

/// As [`cross`], with the lines `radius_m` from the centre.
pub fn cross_of(reach: f32, radius_m: f32) -> Roads {
    let mut r = Roads::default();
    let j = r.junction_of(0.0, 0.0, radius_m);
    for (x, z) in [(-reach, 0.0), (0.0, -reach), (reach, 0.0), (0.0, reach)] {
        r.street(End::Open(x, z), End::At(j), TWO_WAY);
    }
    r
}

/// The car lane at (x, z) that goes the way of (dx, dz), and how far along it that is.
pub fn lane_at(g: &LaneGraph, x: f32, z: f32, dx: f32, dz: f32) -> (LaneId, f32) {
    let pos = WorldPos(DVec3::new(f64::from(x), 0.0, f64::from(z)));
    let found = g.nearest_lane(pos, Vec3::new(dx, 0.0, dz), LaneKindMask::of(LaneKind::Car));
    found.expect("a car lane")
}

/// The junction with this number.
pub fn junction(index: usize) -> JunctionId {
    JunctionId(index as u32)
}
