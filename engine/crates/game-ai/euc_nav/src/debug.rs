//! Debug overlays as coloured line lists, switched by the `nav.debug_draw.*` settings. A
//! viewport or capture tool draws them; navigation does not render.

use std::collections::BTreeMap;

use euc_math::{Vec3, WorldPos};

use crate::{Crowd, NavMesh, PathCorridor, PolyRef};

/// Which overlays to draw (`nav.debug_draw.<overlay>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavDebugFlags {
    pub navmesh: bool,
    pub tiles: bool,
    pub areas: bool,
    pub links: bool,
    pub corridors: bool,
    pub avoidance: bool,
    pub heatmap: bool,
}

/// One coloured line, relative to the origin the caller asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavDebugLine {
    pub a: Vec3,
    pub b: Vec3,
    /// RGBA.
    pub colour: [u8; 4],
}

/// Counts how often each polygon appears in finished paths, for the query heatmap.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryHeat {
    counts: BTreeMap<PolyRef, u32>,
}

impl QueryHeat {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one path's polygons.
    pub fn record(&mut self, corridor: &PathCorridor) {
        for p in corridor.polys() {
            *self.counts.entry(*p).or_insert(0) += 1;
        }
    }

    /// How many recorded paths crossed `poly`.
    pub fn count(&self, poly: PolyRef) -> u32 {
        self.counts.get(&poly).copied().unwrap_or(0)
    }

    fn max(&self) -> u32 {
        self.counts.values().copied().max().unwrap_or(0)
    }
}

/// What else to draw besides the mesh.
#[derive(Default)]
pub struct DebugExtras<'a> {
    pub corridors: &'a [&'a PathCorridor],
    pub crowd: Option<&'a Crowd>,
    pub heat: Option<&'a QueryHeat>,
}

fn area_colour(area: u8) -> [u8; 4] {
    let h = u32::from(area).wrapping_mul(0x9e37_79b9);
    [
        (h >> 24) as u8 | 0x40,
        (h >> 16) as u8 | 0x40,
        (h >> 8) as u8 | 0x40,
        255,
    ]
}

/// The overlays `flags` asks for, in metres relative to `origin`.
pub fn debug_lines(
    mesh: &NavMesh,
    flags: &NavDebugFlags,
    origin: WorldPos,
    extras: &DebugExtras<'_>,
) -> Vec<NavDebugLine> {
    let mut out = Vec::new();
    let mut line = |a: Vec3, b: Vec3, colour: [u8; 4]| out.push(NavDebugLine { a, b, colour });
    let heat_max = extras.heat.map_or(0, QueryHeat::max).max(1);
    for (slot, generation, tile) in mesh
        .slots
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.tile.as_deref().map(|t| (i as u32, s.generation, t)))
    {
        let off = tile.origin().relative_to(origin);
        if flags.tiles {
            let s = tile.size_m();
            let c = [
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(s, 0.0, 0.0),
                Vec3::new(s, 0.0, s),
                Vec3::new(0.0, 0.0, s),
            ];
            for i in 0..4 {
                line(c[i] + off, c[(i + 1) % 4] + off, [255, 255, 255, 255]);
            }
        }
        if flags.navmesh || flags.areas || flags.heatmap {
            for (pi, poly) in tile.polys.iter().enumerate() {
                let pts = tile.poly_points(poly);
                let heat = extras.heat.map_or(0, |h| {
                    h.count(PolyRef::new(slot, generation, pi as u16, tile.key().layer))
                });
                let colour = if flags.heatmap && heat > 0 {
                    let t = (heat * 255 / heat_max) as u8;
                    [t, 0, 255 - t, 255]
                } else if flags.areas {
                    area_colour(poly.area.0)
                } else {
                    [0, 160, 255, 255]
                };
                for i in 0..pts.len() {
                    line(pts[i] + off, pts[(i + 1) % pts.len()] + off, colour);
                }
            }
        }
    }
    if flags.links {
        for (id, link, connected) in mesh.links() {
            let (a, b) = match mesh.link_ends(id) {
                Some((_, s, _, e)) => (s, e),
                None => (link.start, link.end),
            };
            let (a, b) = (a.relative_to(origin), b.relative_to(origin));
            let up = Vec3::new(0.0, 0.5, 0.0);
            let colour = if connected {
                [255, 200, 0, 255]
            } else {
                [255, 0, 0, 255]
            };
            line(a, a + up, colour);
            line(a + up, b + up, colour);
            line(b + up, b, colour);
        }
    }
    if flags.corridors {
        for c in extras.corridors {
            for w in c.waypoints().windows(2) {
                line(
                    w[0].pos.relative_to(origin),
                    w[1].pos.relative_to(origin),
                    [0, 255, 0, 255],
                );
            }
        }
    }
    if let (true, Some(crowd)) = (flags.avoidance, extras.crowd) {
        for (_, agent) in crowd.agents() {
            let p = agent.position().relative_to(origin);
            line(p, p + agent.velocity(), [255, 0, 255, 255]);
            line(p, p + agent.preferred_velocity(), [0, 255, 255, 255]);
            if let Some(c) = agent.corridor().filter(|_| flags.corridors) {
                for w in c.waypoints().windows(2) {
                    line(
                        w[0].pos.relative_to(origin),
                        w[1].pos.relative_to(origin),
                        [0, 255, 0, 255],
                    );
                }
            }
        }
    }
    out
}
