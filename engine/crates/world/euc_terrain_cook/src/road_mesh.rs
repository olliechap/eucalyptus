//! Road meshes and road data per cell (TERR-07): each road's profile extruded along its
//! curve, a pad over each junction, and the lane runs navigation builds its lane graph from.
//!
//! Positions are `f32` offsets from the cell's centre on the ground plane at height 0
//! ([`RoadCellData::origin`]), so they keep their precision anywhere in the world.

use std::collections::BTreeMap;

use euc_math::WorldPos;
use euc_terrain::{JunctionArmRecord, JunctionRecord, LaneRecord, RoadCellData, SplineKind};
use euc_world::{CellId, GridDesc};

use crate::junctions::{open_spans, Junction};
use crate::roads::{RoadCurve, Station};

/// The part of the road meshes that belongs to one cell: plain indexed triangles, front
/// faces anticlockwise. The geometry cook turns these into cluster meshes.
#[derive(Clone, PartialEq, Debug)]
pub struct RoadMeshChunk {
    pub cell: CellId,
    /// Offsets from [`RoadCellData::origin`] of the cell.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// `u` across the road from its profile, `v` along it in repeats of the profile's
    /// texture length.
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// How road meshes and lane lines are cut along the road.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RoadMeshParams {
    /// Metres between cross-sections of the mesh, and between points of a lane line.
    pub spacing_m: f32,
}

impl Default for RoadMeshParams {
    fn default() -> Self {
        RoadMeshParams { spacing_m: 2.0 }
    }
}

/// The distances along a stretch at which it is cut: its two ends and every whole multiple
/// of `spacing_m` between them.
fn cuts(from_m: f32, to_m: f32, spacing_m: f32) -> Vec<f32> {
    let spacing = if spacing_m > 0.01 { spacing_m } else { 0.01 };
    let mut out = vec![from_m];
    let mut k = (from_m / spacing).floor() + 1.0;
    while k * spacing < to_m - 0.01 {
        if k * spacing > from_m + 0.01 {
            out.push(k * spacing);
        }
        k += 1.0;
    }
    out.push(to_m);
    out
}

fn cell_of(grid: &GridDesc, a: &Station, b: &Station) -> CellId {
    let mid = WorldPos(euc_math::DVec3::new(
        (a.pos.0.x + b.pos.0.x) * 0.5,
        0.0,
        (a.pos.0.z + b.pos.0.z) * 0.5,
    ));
    CellId::from_world(mid, 0, grid)
}

fn normalised(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// One vertex of a cross-section, in world space.
struct SectionVertex {
    pos: [f64; 3],
    normal: [f64; 3],
    uv: [f32; 2],
}

/// The road's profile placed at `s_m`: one vertex per profile point, left to right.
fn cross_section(curve: &RoadCurve, s_m: f32) -> Vec<SectionVertex> {
    let here = curve.at(s_m);
    let profile = &curve.road().profile;
    let (rx, rz) = here.right();
    // The road's slope along its direction, from a quarter metre each side.
    let (before, after) = (curve.at(s_m - 0.25), curve.at(s_m + 0.25));
    let run = f64::from(after.s_m - before.s_m);
    let grade = if run > 0.0 {
        (after.pos.0.y - before.pos.0.y) / run
    } else {
        0.0
    };
    let along = [here.dir_x, grade, here.dir_z];
    let lateral = |p: &euc_terrain::ProfilePoint| {
        f64::from(p.edge) * here.half_width_m + f64::from(p.offset_m)
    };
    // The upward normal of the face between two neighbouring profile points, or none where
    // they are in the same place (a hard edge).
    let face = |a: &euc_terrain::ProfilePoint, b: &euc_terrain::ProfilePoint| -> Option<[f64; 3]> {
        let d_lat = lateral(b) - lateral(a);
        let d_up = f64::from(b.height_m) - f64::from(a.height_m) - d_lat * here.tan_bank;
        if d_lat == 0.0 && d_up == 0.0 {
            return None;
        }
        Some(normalised(cross([rx * d_lat, d_up, rz * d_lat], along)))
    };
    let points = &profile.points;
    points
        .iter()
        .enumerate()
        .map(|(at, p)| {
            let lat = lateral(p);
            let surface = here.surface(lat);
            let left = at.checked_sub(1).and_then(|l| face(&points[l], p));
            let right = points.get(at + 1).and_then(|r| face(p, r));
            let normal = match (left, right) {
                (Some(a), Some(b)) => normalised([a[0] + b[0], a[1] + b[1], a[2] + b[2]]),
                (Some(n), None) | (None, Some(n)) => n,
                (None, None) => [0.0, 1.0, 0.0],
            };
            SectionVertex {
                pos: [
                    surface.0.x,
                    surface.0.y + f64::from(p.height_m),
                    surface.0.z,
                ],
                normal,
                uv: [p.u, s_m / profile.v_length_m],
            }
        })
        .collect()
}

struct ChunkBuilder {
    origin: WorldPos,
    chunk: RoadMeshChunk,
}

impl ChunkBuilder {
    fn push(&mut self, vertex: &SectionVertex) -> u32 {
        let index = self.chunk.positions.len() as u32;
        self.chunk.positions.push([
            (vertex.pos[0] - self.origin.0.x) as f32,
            (vertex.pos[1] - self.origin.0.y) as f32,
            (vertex.pos[2] - self.origin.0.z) as f32,
        ]);
        self.chunk.normals.push([
            vertex.normal[0] as f32,
            vertex.normal[1] as f32,
            vertex.normal[2] as f32,
        ]);
        self.chunk.uvs.push(vertex.uv);
        index
    }
}

fn builder<'a>(
    chunks: &'a mut BTreeMap<CellId, ChunkBuilder>,
    grid: &GridDesc,
    cell: CellId,
) -> &'a mut ChunkBuilder {
    chunks.entry(cell).or_insert_with(|| ChunkBuilder {
        origin: RoadCellData::origin(cell, grid),
        chunk: RoadMeshChunk {
            cell,
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
        },
    })
}

/// Builds the road meshes: every road but rivers (their water is environment rendering's)
/// extruded along the stretches outside junctions, and a pad over each junction that meets
/// the roads at their mouths. Chunks come back by ascending cell.
///
/// A stretch of road between two cross-sections belongs to the cell under the middle of its
/// centre line, so a road is cut where it crosses a cell edge and each chunk can stream with
/// its cell. The two sides of a cut repeat the same vertices.
pub fn extrude_roads(
    grid: &GridDesc,
    roads: &[RoadCurve],
    junctions: &[Junction],
    params: &RoadMeshParams,
) -> Vec<RoadMeshChunk> {
    let mut chunks: BTreeMap<CellId, ChunkBuilder> = BTreeMap::new();
    for (road, curve) in roads.iter().enumerate() {
        if curve.road().kind == SplineKind::River {
            continue;
        }
        let profile = &curve.road().profile.points;
        for (from, to) in open_spans(road, curve.length_m(), junctions) {
            let cuts = cuts(from, to, params.spacing_m);
            // The cross-section the last slice ended on, if it went into the same chunk.
            let mut carried: Option<(CellId, u32)> = None;
            for pair in cuts.windows(2) {
                let cell = cell_of(grid, &curve.at(pair[0]), &curve.at(pair[1]));
                let target = builder(&mut chunks, grid, cell);
                let near = match carried {
                    Some((last_cell, base)) if last_cell == cell => base,
                    _ => {
                        let base = target.chunk.positions.len() as u32;
                        for vertex in cross_section(curve, pair[0]) {
                            target.push(&vertex);
                        }
                        base
                    }
                };
                let far = target.chunk.positions.len() as u32;
                for vertex in cross_section(curve, pair[1]) {
                    target.push(&vertex);
                }
                for (at, points) in profile.windows(2).enumerate() {
                    let same_place = points[0].edge == points[1].edge
                        && points[0].offset_m == points[1].offset_m
                        && points[0].height_m == points[1].height_m;
                    if same_place {
                        continue;
                    }
                    let at = at as u32;
                    // Left to right is anticlockwise seen from above with travel going away.
                    target.chunk.indices.extend_from_slice(&[
                        near + at,
                        near + at + 1,
                        far + at,
                        near + at + 1,
                        far + at + 1,
                        far + at,
                    ]);
                }
                carried = Some((cell, far));
            }
        }
    }

    for junction in junctions {
        let cell = CellId::from_world(junction.pos, 0, grid);
        let target = builder(&mut chunks, grid, cell);
        let dominant = roads[junction.dominant_road].road();
        let lift = f64::from(dominant.profile.points[0].height_m);
        let v_length = f64::from(dominant.profile.v_length_m);
        let centre = [junction.pos.0.x, junction.pos.0.y + lift, junction.pos.0.z];
        // The ring: each arm's mouth cross-section, left to right seen from the junction,
        // arm after arm anticlockwise.
        let mut ring: Vec<[f64; 3]> = Vec::new();
        for arm in &junction.arms {
            let mut section = cross_section(&roads[arm.road], arm.s_m);
            if !arm.leaves {
                section.reverse();
            }
            ring.extend(section.iter().map(|v| v.pos));
        }
        let base = target.chunk.positions.len() as u32;
        let mut normals = vec![[0.0f64; 3]; ring.len() + 1];
        let count = ring.len();
        for at in 0..count {
            let next = (at + 1) % count;
            let (a, b) = (ring[next], ring[at]);
            let normal = cross(
                [a[0] - centre[0], a[1] - centre[1], a[2] - centre[2]],
                [b[0] - centre[0], b[1] - centre[1], b[2] - centre[2]],
            );
            // Skip slivers where two ring points coincide.
            if normal[0] == 0.0 && normal[1] == 0.0 && normal[2] == 0.0 {
                continue;
            }
            for slot in [0, next + 1, at + 1] {
                for axis in 0..3 {
                    normals[slot][axis] += normal[axis];
                }
            }
            target.chunk.indices.extend_from_slice(&[
                base,
                base + 1 + next as u32,
                base + 1 + at as u32,
            ]);
        }
        for (slot, pos) in std::iter::once(&centre).chain(ring.iter()).enumerate() {
            target.push(&SectionVertex {
                pos: *pos,
                normal: normalised(normals[slot]),
                uv: [
                    ((pos[0] - centre[0]) / v_length) as f32,
                    ((pos[2] - centre[2]) / v_length) as f32,
                ],
            });
        }
    }
    chunks.into_values().map(|b| b.chunk).collect()
}

fn data(cells: &mut BTreeMap<CellId, RoadCellData>, cell: CellId) -> &mut RoadCellData {
    cells.entry(cell).or_insert_with(|| RoadCellData {
        cell,
        lanes: Vec::new(),
        junctions: Vec::new(),
    })
}

/// Builds each cell's road data: the lanes of every road with lanes, cut at cell edges and
/// stopped at junction mouths, and the junctions centred in the cell. Cells come back
/// ascending; a junction's id is its index in `junctions`.
pub fn cook_road_data(
    grid: &GridDesc,
    roads: &[RoadCurve],
    junctions: &[Junction],
    params: &RoadMeshParams,
) -> Vec<RoadCellData> {
    let mut cells: BTreeMap<CellId, RoadCellData> = BTreeMap::new();
    for (road, curve) in roads.iter().enumerate() {
        let lanes = &curve.road().lanes;
        if lanes.is_empty() {
            continue;
        }
        for (from, to) in open_spans(road, curve.length_m(), junctions) {
            let cuts = cuts(from, to, params.spacing_m);
            // Runs of slices in the same cell: (cell, first cut, last cut).
            let mut runs: Vec<(CellId, usize, usize)> = Vec::new();
            for (at, pair) in cuts.windows(2).enumerate() {
                let cell = cell_of(grid, &curve.at(pair[0]), &curve.at(pair[1]));
                match runs.last_mut() {
                    Some(run) if run.0 == cell => run.2 = at + 1,
                    _ => runs.push((cell, at, at + 1)),
                }
            }
            for (cell, first, last) in runs {
                let origin = RoadCellData::origin(cell, grid);
                for (index, lane) in lanes.iter().enumerate() {
                    let points = cuts[first..=last]
                        .iter()
                        .map(|s| {
                            let p = curve.at(*s).surface(f64::from(lane.offset_m));
                            [
                                (p.0.x - origin.0.x) as f32,
                                (p.0.y - origin.0.y) as f32,
                                (p.0.z - origin.0.z) as f32,
                            ]
                        })
                        .collect();
                    data(&mut cells, cell).lanes.push(LaneRecord {
                        spline_id: curve.road().id,
                        lane: index as u8,
                        kind: lane.kind,
                        direction: lane.direction,
                        width_m: lane.width_m,
                        speed_limit_mps: lane.speed_limit_mps,
                        s_start_m: cuts[first],
                        s_end_m: cuts[last],
                        points,
                    });
                }
            }
        }
    }
    for (id, junction) in junctions.iter().enumerate() {
        let cell = CellId::from_world(junction.pos, 0, grid);
        let origin = RoadCellData::origin(cell, grid);
        data(&mut cells, cell).junctions.push(JunctionRecord {
            id: id as u32,
            pos: [
                (junction.pos.0.x - origin.0.x) as f32,
                (junction.pos.0.y - origin.0.y) as f32,
                (junction.pos.0.z - origin.0.z) as f32,
            ],
            radius_m: junction.radius_m,
            arms: junction
                .arms
                .iter()
                .map(|arm| JunctionArmRecord {
                    spline_id: roads[arm.road].road().id,
                    s_m: arm.s_m,
                    leaves: arm.leaves,
                })
                .collect(),
        });
    }
    cells.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::junctions::{find_junctions, JunctionParams};
    use crate::roads::tests::{grid, point, road};
    use euc_terrain::{LaneDirection, ProfilePoint};

    fn straight(id: u32, from: (f64, f64, f64), to: (f64, f64, f64)) -> RoadCurve {
        RoadCurve::new(road(
            id,
            vec![
                point(from.0, from.1, from.2, 8.0),
                point(to.0, to.1, to.2, 8.0),
            ],
        ))
        .unwrap()
    }

    /// Every triangle's normal, from its winding, in chunk space.
    fn face_normals(chunk: &RoadMeshChunk) -> Vec<[f64; 3]> {
        chunk
            .indices
            .chunks(3)
            .map(|t| {
                let p = |i: u32| chunk.positions[i as usize].map(f64::from);
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                cross(
                    [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                    [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
                )
            })
            .collect()
    }

    #[test]
    fn cuts_fall_on_the_ends_and_on_whole_spacings() {
        assert_eq!(cuts(0.0, 7.0, 2.0), vec![0.0, 2.0, 4.0, 6.0, 7.0]);
        assert_eq!(cuts(3.0, 6.0, 2.0), vec![3.0, 4.0, 6.0]);
        assert_eq!(cuts(3.0, 3.5, 2.0), vec![3.0, 3.5]);
        // Neighbouring stretches cut at the same places, so their meshes line up.
        assert_eq!(cuts(4.0, 9.0, 2.0)[..3], [4.0, 6.0, 8.0]);
        // A spacing of nothing is taken as a centimetre.
        assert!((99..=102).contains(&cuts(0.0, 1.0, 0.0).len()));
    }

    #[test]
    fn a_road_extrudes_to_a_strip_on_its_surface_cut_at_cell_edges() {
        // 20 m along +X from the origin, rising 1 m, across the edge at x = 0 of cells 7|8.
        let curve = straight(1, (-10.0, 2.0, 30.0), (10.0, 3.0, 30.0));
        let g = grid();
        let chunks = extrude_roads(
            &g,
            std::slice::from_ref(&curve),
            &[],
            &RoadMeshParams::default(),
        );
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].cell, CellId::new(0, 7, 8, 0).unwrap());
        assert_eq!(chunks[1].cell, CellId::new(0, 8, 8, 0).unwrap());
        for chunk in &chunks {
            // The road is 20.025 m long: five slices of two triangles in the first cell and,
            // with the short last slice, six in the second; two vertices a cross-section.
            let slices = if chunk.cell.x() == 7 { 5 } else { 6 };
            assert_eq!(chunk.indices.len(), slices * 6);
            assert_eq!(chunk.positions.len(), (slices + 1) * 2);
            assert_eq!(chunk.normals.len(), chunk.positions.len());
            assert_eq!(chunk.uvs.len(), chunk.positions.len());
            assert!(chunk
                .indices
                .iter()
                .all(|i| (*i as usize) < chunk.positions.len()));
            for normal in face_normals(chunk) {
                assert!(normal[1] > 0.0, "a triangle faces down: {normal:?}");
            }
            let origin = RoadCellData::origin(chunk.cell, &g);
            for ((pos, normal), uv) in chunk.positions.iter().zip(&chunk.normals).zip(&chunk.uvs) {
                let world_x = origin.0.x + f64::from(pos[0]);
                let world_z = origin.0.z + f64::from(pos[2]);
                // On the road's edges, 2 cm above its surface.
                assert!((world_z - 26.0).abs() < 1e-3 || (world_z - 34.0).abs() < 1e-3);
                let surface = 2.5 + world_x * 0.05;
                assert!(
                    (f64::from(pos[1]) - (surface + 0.02)).abs() < 2e-3,
                    "{pos:?}"
                );
                // The normal leans back against the 5% climb.
                assert!(normal[1] > 0.99 && normal[0] < -0.04 && normal[0] > -0.06);
                assert!(uv[0] == 0.0 || uv[0] == 1.0);
            }
        }
        // The cut repeats the same world positions on both sides.
        let last = chunks[0].positions[10];
        let first = chunks[1].positions[0];
        assert!((last[0] - 64.0 - (first[0] + 64.0)).abs() < 1e-4);
        assert_eq!(last[1], first[1]);
        assert_eq!(last[2], first[2]);
    }

    #[test]
    fn a_profile_with_a_kerb_gets_hard_edges_and_side_faces() {
        let mut r = road(
            1,
            vec![point(10.0, 0.0, 30.0, 8.0), point(20.0, 0.0, 30.0, 8.0)],
        );
        let p = |edge: f32, offset_m: f32, height_m: f32| ProfilePoint {
            edge,
            offset_m,
            height_m,
            u: 0.0,
        };
        // Road bed, then a kerb standing 0.2 m up at the right edge, 0.3 m wide.
        r.profile.points = vec![
            p(-1.0, 0.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(1.0, 0.0, 0.2),
            p(1.0, 0.0, 0.2),
            p(1.0, 0.3, 0.2),
        ];
        let curve = RoadCurve::new(r).unwrap();
        let chunks = extrude_roads(&grid(), &[curve], &[], &RoadMeshParams { spacing_m: 10.0 });
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        // One slice; three real faces (bed, kerb side, kerb top), two skipped hard edges.
        assert_eq!(chunk.indices.len(), 3 * 6);
        assert_eq!(chunk.positions.len(), 12);
        // Bed vertices point up; the kerb's side faces the road (-Z here, since +Z is right).
        assert!(chunk.normals[1][1] > 0.999);
        assert!(chunk.normals[2][2] < -0.999 && chunk.normals[3][2] < -0.999);
        assert!(chunk.normals[4][1] > 0.999 && chunk.normals[5][1] > 0.999);
    }

    #[test]
    fn a_crossing_gets_a_pad_that_meets_the_roads_at_their_mouths() {
        let roads = [
            straight(1, (10.0, 3.0, 60.0), (110.0, 3.0, 60.0)),
            straight(2, (60.0, 3.0, 10.0), (60.0, 3.0, 110.0)),
        ];
        let junctions = find_junctions(&roads, &JunctionParams::default());
        assert_eq!(junctions.len(), 1);
        let chunks = extrude_roads(&grid(), &roads, &junctions, &RoadMeshParams::default());
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        let origin = RoadCellData::origin(chunk.cell, &grid());
        for normal in face_normals(chunk) {
            assert!(normal[1] > 0.0, "a triangle faces down: {normal:?}");
        }
        // The pad is the last nine vertices: its centre and four mouths of two vertices.
        let pad = chunk.positions.len() - 9;
        let centre = chunk.positions[pad];
        assert!((f64::from(centre[0]) + origin.0.x - 60.0).abs() < 1e-3);
        assert!((f64::from(centre[2]) + origin.0.z - 60.0).abs() < 1e-3);
        assert!((centre[1] - 3.02).abs() < 1e-3);
        let radius = f64::from(junctions[0].radius_m);
        for ring in &chunk.positions[pad + 1..] {
            // Each ring vertex is a road vertex too: the pad joins the roads without a gap.
            let twins = chunk.positions[..pad].iter().filter(|p| *p == ring).count();
            assert_eq!(twins, 1, "{ring:?}");
            let (dx, dz) = (
                f64::from(ring[0]) + origin.0.x - 60.0,
                f64::from(ring[2]) + origin.0.z - 60.0,
            );
            let far = dx.abs().max(dz.abs());
            let near = dx.abs().min(dz.abs());
            assert!((far - radius).abs() < 1e-3 && (near - 4.0).abs() < 1e-3);
        }
        // No road vertex is inside the junction.
        for pos in &chunk.positions[..pad] {
            let (dx, dz) = (
                f64::from(pos[0]) + origin.0.x - 60.0,
                f64::from(pos[2]) + origin.0.z - 60.0,
            );
            assert!(dx.abs().max(dz.abs()) >= radius - 1e-3);
        }
        // Four fan triangles between the arms, four across the mouths.
        let pad_triangles = chunk
            .indices
            .chunks(3)
            .filter(|t| t[0] as usize == pad)
            .count();
        assert_eq!(pad_triangles, 8);
    }

    #[test]
    fn rivers_get_no_mesh() {
        let mut r = road(
            1,
            vec![point(10.0, 0.0, 30.0, 8.0), point(60.0, 0.0, 30.0, 8.0)],
        );
        r.kind = SplineKind::River;
        let curve = RoadCurve::new(r).unwrap();
        assert!(extrude_roads(&grid(), &[curve], &[], &RoadMeshParams::default()).is_empty());
    }

    #[test]
    fn lanes_are_cut_at_cell_edges_and_stop_at_junction_mouths() {
        let roads = [
            // Crosses from cell (8, 8) into (9, 8) at x = 128.
            straight(1, (100.0, 3.0, 60.0), (160.0, 3.0, 60.0)),
            straight(2, (140.0, 3.0, 20.0), (140.0, 3.0, 100.0)),
        ];
        let junctions = find_junctions(&roads, &JunctionParams::default());
        let g = grid();
        let cells = cook_road_data(&g, &roads, &junctions, &RoadMeshParams::default());
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].cell, CellId::new(0, 8, 8, 0).unwrap());
        assert_eq!(cells[1].cell, CellId::new(0, 9, 8, 0).unwrap());
        // The first cell holds road 1's two lanes up to the cell edge and no junction.
        assert_eq!(cells[0].lanes.len(), 2);
        assert!(cells[0].junctions.is_empty());
        let lane = &cells[0].lanes[1];
        assert_eq!((lane.spline_id, lane.lane), (1, 1));
        assert_eq!(lane.direction, LaneDirection::Forward);
        assert_eq!((lane.s_start_m, lane.s_end_m), (0.0, 28.0));
        assert_eq!(lane.points.len(), 15);
        // 1.5 m right of the centre line (+Z), 3 m up, from x = 100 to the edge at 128,
        // relative to the cell centre (64, 0, 64).
        assert_eq!(lane.points[0], [36.0, 3.0, -2.5]);
        assert_eq!(lane.points[14], [64.0, 3.0, -2.5]);
        assert_eq!(cells[0].lanes[0].points[0], [36.0, 3.0, -5.5]);

        // The second cell: road 1 from the edge to the mouth and from the far mouth to its
        // end, road 2 on both sides of the junction; two lanes each.
        let radius = junctions[0].radius_m;
        let runs: Vec<(u32, u8, f32, f32)> = cells[1]
            .lanes
            .iter()
            .map(|l| (l.spline_id, l.lane, l.s_start_m, l.s_end_m))
            .collect();
        assert_eq!(
            runs,
            vec![
                (1, 0, 28.0, 40.0 - radius),
                (1, 1, 28.0, 40.0 - radius),
                (1, 0, 40.0 + radius, 60.0),
                (1, 1, 40.0 + radius, 60.0),
                (2, 0, 0.0, 40.0 - radius),
                (2, 1, 0.0, 40.0 - radius),
                (2, 0, 40.0 + radius, 80.0),
                (2, 1, 40.0 + radius, 80.0),
            ]
        );
        assert_eq!(cells[1].junctions.len(), 1);
        let junction = &cells[1].junctions[0];
        assert_eq!(junction.id, 0);
        assert_eq!(junction.pos, [140.0 - 192.0, 3.0, 60.0 - 64.0]);
        assert_eq!(junction.radius_m, radius);
        assert_eq!(junction.arms.len(), 4);
        for cell in &cells {
            assert_eq!(RoadCellData::decode(&cell.encode()).as_ref(), Ok(cell));
        }
    }

    #[test]
    fn roads_without_lanes_write_no_lane_records() {
        let mut r = road(
            1,
            vec![point(10.0, 0.0, 30.0, 8.0), point(60.0, 0.0, 30.0, 8.0)],
        );
        r.lanes.clear();
        let curve = RoadCurve::new(r).unwrap();
        assert!(cook_road_data(&grid(), &[curve], &[], &RoadMeshParams::default()).is_empty());
    }
}
