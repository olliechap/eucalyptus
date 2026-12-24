//! What a source sees through portals (WPART-40): the geometry of a line of sight that goes
//! through one portal after another. [`crate::PortalGraph`] walks the portals; this module says
//! what is behind each.
//!
//! A source has a place and no direction (a camera turns faster than a disk reads), so what it
//! sees through a portal is everything straight behind the portal's rectangle: a pyramid from
//! the source's place, cut off at the portal. The view may also start anywhere within a margin
//! of that place: a camera hangs behind the pawn that is the source, and the source moves on
//! before what comes into view is read. Everything here errs outwards: what some line from
//! within the margin reaches through the portals is never left out, and a little more may be let
//! in.

use euc_math::{DAabb, DVec3, WorldPos};

use crate::spatial::{add, box_touches, cross, dot, scale};
use crate::{PortalRecord, WorldPlane};

/// Below this, in metres, a length is none.
const TINY_M: f64 = 1.0e-6;

fn sub(a: DVec3, b: DVec3) -> DVec3 {
    add(a, scale(b, -1.0))
}

/// The volume behind a portal that a source can see: the inner side of every plane. No planes:
/// everything.
#[derive(Clone, Debug, Default)]
pub(crate) struct SightVolume {
    planes: Vec<WorldPlane>,
}

impl SightVolume {
    /// Whether some of `bounds` may be in sight: never false for a box that is.
    pub(crate) fn touches(&self, bounds: DAabb) -> bool {
        box_touches(&self.planes, bounds)
    }

    /// The part of `polygon`, a convex one, that is in the volume; empty when none is.
    fn clip(&self, polygon: Vec<DVec3>) -> Vec<DVec3> {
        let mut polygon = polygon;
        for plane in &self.planes {
            // A corner on the plane is in, whatever the rounding.
            let height = |p: DVec3| dot(plane.normal, p) + plane.d + TINY_M;
            let mut kept = Vec::with_capacity(polygon.len() + 1);
            for (i, &a) in polygon.iter().enumerate() {
                let b = polygon[(i + 1) % polygon.len()];
                let (ha, hb) = (height(a), height(b));
                if ha >= 0.0 {
                    kept.push(a);
                }
                if (ha >= 0.0) != (hb >= 0.0) {
                    kept.push(add(a, scale(sub(b, a), ha / (ha - hb))));
                }
            }
            polygon = kept;
        }
        polygon
    }

    /// What a view from within `margin_m` of `eye`, that can see this volume, sees through
    /// `portal`; none when the portal itself is not in this volume.
    pub(crate) fn through(
        &self,
        portal: &PortalRecord,
        eye: WorldPos,
        margin_m: f64,
    ) -> Option<SightVolume> {
        let polygon = self.clip(corners(portal));
        if polygon.is_empty() {
            return None;
        }
        let eye = eye.0;
        let normal = portal_normal(portal);
        // As good as in the doorway: some view is through it already.
        if distance_to_polygon(eye, &polygon, normal) <= margin_m.max(TINY_M) {
            return Some(SightVolume::default());
        }
        let mut planes = Vec::with_capacity(polygon.len() + 1);
        // Only what is on the far side of the portal, unless the view may start on either.
        let side = dot(normal, sub(eye, portal.centre.0));
        if side.abs() > margin_m {
            let away = if side > 0.0 {
                scale(normal, -1.0)
            } else {
                normal
            };
            planes.push(WorldPlane::from_point_normal(portal.centre, away));
        }
        let middle = scale(
            polygon.iter().copied().fold(DVec3::new(0.0, 0.0, 0.0), add),
            1.0 / polygon.len() as f64,
        );
        for (i, &a) in polygon.iter().enumerate() {
            let edge = sub(polygon[(i + 1) % polygon.len()], a);
            if edge.length() <= TINY_M {
                continue;
            }
            let edge = scale(edge, 1.0 / edge.length());
            // From the edge's line to the eye, square to the edge.
            let out = sub(eye, a);
            let out = sub(out, scale(edge, dot(out, edge)));
            let distance = out.length();
            if distance <= margin_m.max(TINY_M) {
                continue;
            }
            // The plane through the edge that has every view within the margin on its outer side
            // or on it. A line from such a view through the portal is on the inner side once it
            // is through. With no margin it is the plane through the edge and the eye.
            let out = scale(out, 1.0 / distance);
            let mut across = cross(edge, out);
            let inwards = sub(middle, a);
            if dot(across, inwards) < 0.0 {
                across = scale(across, -1.0);
            }
            let sine = margin_m.max(0.0) / distance;
            let cosine = (1.0 - sine * sine).max(0.0).sqrt();
            let inner = add(scale(out, -sine), scale(across, cosine));
            // Seen from so far to the side that the edge bounds nothing.
            if dot(inner, inwards) > TINY_M {
                planes.push(WorldPlane::from_point_normal(WorldPos(a), inner));
            }
        }
        Some(SightVolume { planes })
    }
}

fn portal_normal(portal: &PortalRecord) -> DVec3 {
    let [x, y, z] = portal.normal.map(f64::from);
    DVec3::new(x, y, z)
}

/// The corners of the portal's rectangle, in order round it. Its height runs as near to straight
/// up as its normal allows. A hatch in a floor has no such direction, and the record does not say
/// how it is turned, so it is taken as the square that holds it whichever way that is.
fn corners(portal: &PortalRecord) -> Vec<DVec3> {
    let n = portal_normal(portal);
    let [mut width, mut height] = portal.half_extents.map(f64::from);
    let mut towards = DVec3::new(0.0, 1.0, 0.0);
    if n.y.abs() > 0.99 {
        width = (width * width + height * height).sqrt() * std::f64::consts::SQRT_2;
        height = width;
        towards = DVec3::new(0.0, 0.0, 1.0);
    }
    let up = sub(towards, scale(n, dot(n, towards)));
    let up = scale(up, 1.0 / up.length().max(TINY_M));
    let side = cross(up, n);
    let at = |s: f64, u: f64| add(portal.centre.0, add(scale(side, s), scale(up, u)));
    vec![
        at(-width, -height),
        at(width, -height),
        at(width, height),
        at(-width, height),
    ]
}

/// The distance from `p` to the flat convex `polygon` whose plane has the unit `normal`.
fn distance_to_polygon(p: DVec3, polygon: &[DVec3], normal: DVec3) -> f64 {
    let height = dot(normal, sub(p, polygon[0]));
    let foot = sub(p, scale(normal, height));
    let (mut left, mut right) = (false, false);
    let mut to_edge = f64::INFINITY;
    for (i, &a) in polygon.iter().enumerate() {
        let edge = sub(polygon[(i + 1) % polygon.len()], a);
        let turn = dot(cross(edge, sub(foot, a)), normal);
        left |= turn > 0.0;
        right |= turn < 0.0;
        let along = (dot(edge, sub(p, a)) / dot(edge, edge).max(TINY_M * TINY_M)).clamp(0.0, 1.0);
        to_edge = to_edge.min(sub(p, add(a, scale(edge, along))).length());
    }
    if left && right {
        to_edge
    } else {
        height.abs()
    }
}

#[cfg(test)]
mod tests {
    use euc_math::{Rng, StreamId};

    use super::*;
    use crate::{InteriorId, PortalId, PortalKind};

    fn v(x: f64, y: f64, z: f64) -> DVec3 {
        DVec3::new(x, y, z)
    }

    fn portal(centre: DVec3, normal: [f32; 3], half_extents: [f32; 2]) -> PortalRecord {
        PortalRecord {
            id: PortalId(1),
            from: InteriorId(1),
            to: None,
            kind: PortalKind::Opening,
            flags: 0,
            door: None,
            centre: WorldPos(centre),
            normal,
            half_extents,
        }
    }

    fn cube(at: DVec3, half: f64) -> DAabb {
        DAabb::from_center_half_extents(WorldPos(at), v(half, half, half))
    }

    /// A door 2 m wide and 2 m high in the wall x = 0, seen from 10 m inside.
    #[test]
    fn a_door_shows_what_is_straight_behind_it() {
        let door = portal(v(0.0, 1.0, 0.0), [1.0, 0.0, 0.0], [1.0, 1.0]);
        let eye = WorldPos(v(-10.0, 1.0, 0.0));
        let sees = |margin: f64, at: DVec3| {
            SightVolume::default()
                .through(&door, eye, margin)
                .unwrap()
                .touches(cube(at, 0.1))
        };
        // At 100 m the pyramid is 11 times the door: 11 m to each side.
        assert!(sees(0.0, v(100.0, 1.0, 0.0)));
        assert!(sees(0.0, v(100.0, 1.0, 10.8)));
        assert!(!sees(0.0, v(100.0, 1.0, 11.3)));
        assert!(!sees(0.0, v(100.0, 13.0, 0.0)));
        // Not the near side of the wall, nor along it.
        assert!(!sees(0.0, v(-5.0, 1.0, 0.0)));
        assert!(!sees(0.0, v(0.5, 1.0, 30.0)));
        // A camera up to 2 m from there sees further round the edges: about 20 m further, 100 m on.
        assert!(sees(2.0, v(100.0, 1.0, 30.0)));
        assert!(!sees(2.0, v(100.0, 1.0, 40.0)));
        // Within the margin of the doorway there is no telling.
        assert!(sees(10.5, v(-50.0, 1.0, 40.0)));
    }

    #[test]
    fn a_second_door_out_of_line_is_not_seen_through_the_first() {
        let first = portal(v(0.0, 1.0, 0.0), [1.0, 0.0, 0.0], [1.0, 1.0]);
        let in_line = portal(v(10.0, 1.0, 1.5), [-1.0, 0.0, 0.0], [1.0, 1.0]);
        let aside = portal(v(10.0, 1.0, 8.0), [1.0, 0.0, 0.0], [1.0, 1.0]);
        let eye = WorldPos(v(-10.0, 1.0, 0.0));
        let volume = SightVolume::default().through(&first, eye, 0.0).unwrap();
        assert!(volume.through(&aside, eye, 0.0).is_none());
        // The second door shows only what the first leaves of it: from z = 0.5 to 2 there.
        let beyond = volume.through(&in_line, eye, 0.0).unwrap();
        assert!(beyond.touches(cube(v(30.0, 1.0, 3.5), 0.1)));
        assert!(!beyond.touches(cube(v(30.0, 1.0, 4.3), 0.1)));
        assert!(!beyond.touches(cube(v(30.0, 1.0, 0.8), 0.1)));
    }

    #[test]
    fn a_hatch_in_the_floor_shows_the_room_below() {
        let hatch = portal(v(0.0, 0.0, 0.0), [0.0, 1.0, 0.0], [1.0, 0.5]);
        let volume = SightVolume::default()
            .through(&hatch, WorldPos(v(0.0, 2.0, 0.0)), 0.0)
            .unwrap();
        assert!(volume.touches(cube(v(1.5, -2.0, 0.5), 0.1)));
        assert!(!volume.touches(cube(v(0.0, 1.0, 0.0), 0.1)));
        assert!(!volume.touches(cube(v(9.0, -2.0, 0.0), 0.1)));
    }

    /// Every line from within the margin through one or two portals ends in what they show.
    #[test]
    fn nothing_in_line_with_the_doors_is_left_out() {
        let mut rng = Rng::stream(40, StreamId::from_name("view"));
        let mut unit = move || f64::from(rng.next_u32()) / f64::from(u32::MAX) * 2.0 - 1.0;
        let mut seen = 0;
        for _ in 0..20_000 {
            let (a, b) = (unit() * 3.0, unit());
            let length = (a * a + b * b + 1.0).sqrt();
            let normal = [1.0 / length, b / length, a / length].map(|n| n as f32);
            let first = portal(
                v(unit(), unit(), unit()),
                normal,
                [unit().abs() as f32 + 0.1, unit().abs() as f32 * 3.0 + 0.1],
            );
            let eye = v(-6.0 + unit() * 5.0, unit() * 4.0, unit() * 8.0);
            let margin = (unit() * 2.0).max(0.0);
            let from = add(
                eye,
                scale(v(unit(), unit(), unit()), margin / 3.0f64.sqrt()),
            );
            // A point of the first portal, and the line on through it.
            let quad = corners(&first);
            let (s, t) = (unit() * 0.5 + 0.5, unit() * 0.5 + 0.5);
            let on = add(
                quad[0],
                add(
                    scale(sub(quad[1], quad[0]), s),
                    scale(sub(quad[3], quad[0]), t),
                ),
            );
            let line = |share: f64| add(from, scale(sub(on, from), share));
            let volume = SightVolume::default()
                .through(&first, WorldPos(eye), margin)
                .unwrap();
            let point = |p: DVec3| DAabb {
                min: WorldPos(sub(p, v(1.0e-5, 1.0e-5, 1.0e-5))),
                max: WorldPos(add(p, v(1.0e-5, 1.0e-5, 1.0e-5))),
            };
            for share in [1.0, 1.5, 4.0, 40.0] {
                assert!(
                    volume.touches(point(line(share))),
                    "{first:?} from {from:?}"
                );
            }
            // A second portal on that line, and past it.
            let second = portal(line(2.0), [0.0, 0.0, 1.0], [0.4, 0.4]);
            let beyond = volume
                .through(&second, WorldPos(eye), margin)
                .expect("the line goes through its middle");
            assert!(beyond.touches(point(line(3.0))), "{second:?} from {from:?}");
            seen += 1;
        }
        assert_eq!(seen, 20_000);
    }
}
