//! Spline debug lines (TERR-12): each road's centre line and both edges along its stations,
//! in metres from an origin, for tools and the studio's overlays. Tile and hole lines are
//! `euc_terrain::draw_tiles`.

use euc_diagnostics::DebugDraw;
use euc_math::WorldPos;

use crate::RoadCurve;

/// Draws each road's centre line and its two edges, a line every 8 stations (about 4 m)
/// plus the last. Returns the lines drawn.
pub fn draw_splines(roads: &[RoadCurve], origin: WorldPos, draw: &mut DebugDraw) -> usize {
    let before = draw.lines().len();
    for road in roads {
        let stations = road.stations();
        if stations.len() < 2 {
            continue;
        }
        let mut picks: Vec<usize> = (0..stations.len()).step_by(8).collect();
        if picks.last() != Some(&(stations.len() - 1)) {
            picks.push(stations.len() - 1);
        }
        for pair in picks.windows(2) {
            let (a, b) = (&stations[pair[0]], &stations[pair[1]]);
            for lateral in [-1.0, 0.0, 1.0] {
                draw.line(
                    a.surface(lateral * a.half_width_m).relative_to(origin),
                    b.surface(lateral * b.half_width_m).relative_to(origin),
                );
            }
        }
    }
    draw.lines().len() - before
}
