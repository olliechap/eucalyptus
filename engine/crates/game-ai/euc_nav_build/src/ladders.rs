//! Ladders: each [`NavLadder`] becomes a two-way ladder link from the floor at its foot to the
//! ledge at its top, found by probing the input triangles on either side of its thin axis.

use euc_math::{Vec3, WorldPos};
use euc_nav::{AgentProfile, NavLink, NavLinkKind};

use crate::{NavGeometry, NavInput, NavLadder};

/// How far above or below the ladder's ends a floor may sit and still count as its landing.
const LANDING_SLACK_M: f32 = 0.6;

/// The input's authored links followed by a link for every ladder that joins two floors.
pub(crate) fn authored_links(
    input: &NavInput,
    origin: WorldPos,
    profile: &AgentProfile,
) -> Vec<NavLink> {
    let mut links = input.links.clone();
    links.extend(
        input
            .ladders
            .iter()
            .filter_map(|l| ladder_link(&input.geometry, l, origin, profile)),
    );
    links
}

/// The highest upward-facing surface at `(x, z)` no higher than `below`.
fn floor_at(geometry: &NavGeometry, x: f32, z: f32, below: f32) -> Option<f32> {
    let mut best: Option<f32> = None;
    for t in &geometry.triangles {
        let [Some(a), Some(b), Some(c)] = t.map(|k| geometry.vertices.get(k as usize).copied())
        else {
            continue;
        };
        let n = (b - a).cross(c - a);
        if n.y.abs() < 0.5 * n.length() {
            continue;
        }
        // Barycentric coordinates in the xz plane.
        let d = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
        if d.abs() < 1e-9 {
            continue;
        }
        let u = ((x - a.x) * (c.z - a.z) - (c.x - a.x) * (z - a.z)) / d;
        let v = ((b.x - a.x) * (z - a.z) - (x - a.x) * (b.z - a.z)) / d;
        if u < -1e-4 || v < -1e-4 || u + v > 1.0 + 1e-4 {
            continue;
        }
        let y = a.y + u * (b.y - a.y) + v * (c.y - a.y);
        if y <= below && best.is_none_or(|m| y > m) {
            best = Some(y);
        }
    }
    best
}

fn ladder_link(
    geometry: &NavGeometry,
    ladder: &NavLadder,
    origin: WorldPos,
    profile: &AgentProfile,
) -> Option<NavLink> {
    let (min, max) = (ladder.min, ladder.max);
    let centre = (min + max) * 0.5;
    // Climbed from the thin side: across x when it is thinner on x, else across z.
    let across = if max.x - min.x <= max.z - min.z {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let half = ((max - min) * 0.5).dot(across);
    let reach = half + profile.radius_m + 0.3;
    for side in [1.0f32, -1.0] {
        let top_xz = centre + across * (side * reach);
        let foot_xz = centre - across * (side * reach);
        let top = floor_at(geometry, top_xz.x, top_xz.z, max.y + LANDING_SLACK_M)
            .filter(|y| (y - max.y).abs() <= LANDING_SLACK_M);
        let foot = floor_at(geometry, foot_xz.x, foot_xz.z, min.y + LANDING_SLACK_M)
            .filter(|y| (y - min.y).abs() <= LANDING_SLACK_M);
        if let (Some(ty), Some(fy)) = (top, foot) {
            if ty - fy <= profile.max_step_m {
                return None;
            }
            let at = |p: Vec3, y: f32| origin.offset(Vec3::new(p.x, y, p.z));
            let mut l = NavLink::new(NavLinkKind::Ladder, at(foot_xz, fy), at(top_xz, ty), true);
            l.radius_m = 0.6;
            l.anim_tag = Some("ladder".into());
            return Some(l);
        }
    }
    None
}
