//! From terrain's road data to navigation's lane cook, for the tests that go on with a bake's roads.

use euc_nav::{LaneChunkKey, LaneKind as NavLaneKind};
use euc_nav_build::{JunctionArmInput, JunctionInput, LaneCellInput, LaneRunInput, LaneTravel};

/// What a world's lane cook does with terrain's road data (as `euc_terrain_cook`'s
/// `lane_export.rs` does).
pub fn lane_input(data: &euc_terrain::RoadCellData, grid: &euc_world::GridDesc) -> LaneCellInput {
    use euc_terrain::{LaneDirection, LaneKind};
    LaneCellInput {
        chunk: LaneChunkKey(data.cell.to_bits()),
        origin: euc_terrain::RoadCellData::origin(data.cell, grid),
        runs: data
            .lanes
            .iter()
            .map(|l| LaneRunInput {
                road: l.spline_id,
                lane: l.lane,
                kind: match l.kind {
                    LaneKind::Car => NavLaneKind::Car,
                    LaneKind::Bus => NavLaneKind::Bus,
                    LaneKind::Bike => NavLaneKind::Bike,
                    LaneKind::Tram => NavLaneKind::Tram,
                    LaneKind::Rail => NavLaneKind::Rail,
                    LaneKind::Sidewalk => NavLaneKind::Sidewalk,
                    LaneKind::Parking => NavLaneKind::Parking,
                },
                travel: match l.direction {
                    LaneDirection::Forward => LaneTravel::Forward,
                    LaneDirection::Backward => LaneTravel::Backward,
                    LaneDirection::Both => LaneTravel::Both,
                },
                width_m: l.width_m,
                speed_limit_mps: l.speed_limit_mps,
                s_start_m: l.s_start_m,
                s_end_m: l.s_end_m,
                points: l
                    .points
                    .iter()
                    .map(|p| euc_math::Vec3::new(p[0], p[1], p[2]))
                    .collect(),
            })
            .collect(),
        junctions: data
            .junctions
            .iter()
            .map(|j| JunctionInput {
                id: j.id,
                pos: euc_math::Vec3::new(j.pos[0], j.pos[1], j.pos[2]),
                radius_m: j.radius_m,
                arms: j
                    .arms
                    .iter()
                    .map(|a| JunctionArmInput {
                        road: a.spline_id,
                        s_m: a.s_m,
                    })
                    .collect(),
            })
            .collect(),
    }
}
