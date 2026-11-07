//! TILE-09 and TILE-10: sector and circle overlaps, and rays against bodies.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use euc_math::Vec2;

use crate::{
    overlap_arc, overlap_circle, Blocker, Body, CellClass, CellClasses, CellGrid, CollisionWorld,
    Sector,
};

/// A 20 x 20 open room of 1 m cells, value 1 solid, with one wall cell at `wall` if given.
fn room(wall: Option<(i32, i32)>) -> CollisionWorld {
    let mut classes = CellClasses::new();
    classes.set(0, CellClass::OPEN);
    let mut grid = CellGrid::filled(20, 20, 0);
    if let Some((c, r)) = wall {
        assert!(grid.set(c, r, 1));
    }
    CollisionWorld::single(classes, 1.0, grid, 1)
}

fn body(id: u32, x: f32, y: f32, radius: f32) -> Body {
    Body {
        id,
        pos: Vec2::new(x, y),
        radius,
    }
}

#[test]
fn circle_overlap_counts_the_body_radius_in_slice_order() {
    let bodies = [
        body(7, 3.0, 0.0, 0.5),
        body(3, 2.0, 0.0, 0.0),
        body(9, 3.6, 0.0, 0.5),
    ];
    let mut out = vec![99];
    overlap_circle(&bodies, Vec2::ZERO, 2.5, &mut out);
    // 3.0 - 0.5 touches 2.5 exactly; 3.6 - 0.5 does not.
    assert_eq!(out, vec![7, 3]);
    overlap_circle(&bodies, Vec2::ZERO, f32::NAN, &mut out);
    assert!(out.is_empty());
}

#[test]
fn arc_angle_and_radius_edges() {
    let arc = Sector::new(Vec2::ZERO, Vec2::new(2.0, 0.0), FRAC_PI_4, 2.0);
    // Points (radius 0): ahead, on the edge ray, just outside the angle, behind, too far.
    assert!(arc.overlaps(Vec2::new(1.0, 0.0), 0.0));
    assert!(arc.overlaps(Vec2::new(1.0, 0.999), 0.0));
    assert!(!arc.overlaps(Vec2::new(1.0, 1.05), 0.0));
    assert!(!arc.overlaps(Vec2::new(-1.0, 0.0), 0.0));
    assert!(arc.overlaps(Vec2::new(2.0, 0.0), 0.0));
    assert!(!arc.overlaps(Vec2::new(2.01, 0.0), 0.0));
    // A body outside the angle whose circle crosses an edge counts; one beside the origin too.
    assert!(arc.overlaps(Vec2::new(1.0, 1.3), 0.3));
    assert!(!arc.overlaps(Vec2::new(1.0, 1.6), 0.3));
    assert!(arc.overlaps(Vec2::new(-0.2, 0.0), 0.3));
    // Reach adds the body radius.
    assert!(arc.overlaps(Vec2::new(2.4, 0.0), 0.5));
    // A half angle past 90 degrees reaches behind the shoulder line; π is a full circle.
    let wide = Sector::new(Vec2::ZERO, Vec2::new(1.0, 0.0), FRAC_PI_2 + 0.5, 2.0);
    assert!(wide.overlaps(Vec2::new(-0.3, 1.0), 0.0));
    assert!(!wide.overlaps(Vec2::new(-1.0, 0.0), 0.0));
    let full = Sector::new(Vec2::ZERO, Vec2::new(1.0, 0.0), PI * 2.0, 2.0);
    assert!(full.overlaps(Vec2::new(-1.5, 0.0), 0.0));
    // Bad input faces +x and has no reach.
    let bad = Sector::new(
        Vec2::ZERO,
        Vec2::new(f32::NAN, 0.0),
        f32::NAN,
        f32::INFINITY,
    );
    assert_eq!(bad.facing(), Vec2::new(1.0, 0.0));
    assert_eq!(bad.radius(), 0.0);
}

#[test]
fn arc_query_lists_ids_in_order_and_walls_block_the_visible_one() {
    let w = room(Some((5, 5)));
    let origin = Vec2::new(3.5, 5.5);
    let arc = Sector::new(origin, Vec2::new(1.0, 0.0), FRAC_PI_4, 4.0);
    let bodies = [
        body(1, 6.5, 5.5, 0.3), // ahead, behind the wall cell at (5, 5)
        body(2, 5.5, 6.8, 0.3), // ahead and to the side, in the open
        body(3, 1.0, 5.5, 0.3), // behind
    ];
    let mut out = Vec::new();
    overlap_arc(&bodies, &arc, &mut out);
    assert_eq!(out, vec![1, 2]);
    w.overlap_arc_visible(&bodies, &arc, &mut out);
    assert_eq!(out, vec![2]);
    // The same query twice gives the same answer.
    let mut again = Vec::new();
    w.overlap_arc_visible(&bodies, &arc, &mut again);
    assert_eq!(out, again);
}

#[test]
fn ray_hits_the_nearest_body_before_the_wall() {
    let mut w = room(Some((10, 2)));
    let origin = Vec2::new(1.5, 2.5);
    let east = Vec2::new(1.0, 0.0);
    let bodies = [
        body(1, 8.5, 2.5, 0.4),
        body(2, 5.5, 2.9, 0.4), // nearer, and the ray passes 0.4 from its centre
        body(3, 12.5, 2.5, 0.4), // beyond the wall
        body(4, 1.5, 2.5, 0.4), // the shooter
    ];
    let hit = w
        .raycast_bodies(&bodies, origin, east, 30.0, 0.0, Some(4))
        .unwrap();
    assert_eq!((hit.id, hit.index), (2, 1));
    assert!((hit.point.x - 5.5).abs() < 1e-4, "{hit:?}");
    // Without padding a body 0.45 off the ray is missed; with 0.1 of padding it is hit.
    let off = [body(5, 5.5, 2.95, 0.4)];
    assert!(w
        .raycast_bodies(&off, origin, east, 30.0, 0.0, None)
        .is_none());
    assert_eq!(
        w.raycast_bodies(&off, origin, east, 30.0, 0.1, None)
            .map(|h| h.id),
        Some(5)
    );
    // The wall at x = 10 stops the ray before body 3.
    let far = [bodies[2]];
    assert!(w
        .raycast_bodies(&far, origin, east, 30.0, 0.0, None)
        .is_none());
    // A blocker that stops rays does too; one that does not, does not.
    let open = [bodies[0]];
    let id = w.add_blocker(Blocker {
        center: Vec2::new(7.0, 2.5),
        half_extents: Vec2::new(0.2, 1.0),
        angle: 0.0,
        blocks_rays: true,
    });
    assert!(w
        .raycast_bodies(&open, origin, east, 30.0, 0.0, None)
        .is_none());
    w.remove_blocker(id);
    w.add_blocker(Blocker {
        center: Vec2::new(7.0, 2.5),
        half_extents: Vec2::new(0.2, 1.0),
        angle: 0.0,
        blocks_rays: false,
    });
    assert_eq!(
        w.raycast_bodies(&open, origin, east, 30.0, 0.0, None)
            .map(|h| h.id),
        Some(1)
    );
    // Too short a ray, a ray pointing away, and a bad direction miss.
    assert!(w
        .raycast_bodies(&open, origin, east, 5.0, 0.0, None)
        .is_none());
    assert!(w
        .raycast_bodies(&open, origin, -east, 30.0, 0.0, None)
        .is_none());
    assert!(w
        .raycast_bodies(&open, origin, Vec2::ZERO, 30.0, 0.0, None)
        .is_none());
}

#[test]
fn ray_ties_go_to_the_earlier_body_and_an_origin_inside_is_distance_zero() {
    let w = room(None);
    let origin = Vec2::new(1.5, 2.5);
    let east = Vec2::new(1.0, 0.0);
    let twins = [body(8, 6.0, 2.5, 0.5), body(4, 6.0, 2.5, 0.5)];
    let hit = w
        .raycast_bodies(&twins, origin, east, 30.0, 0.0, None)
        .unwrap();
    assert_eq!(hit.id, 8);
    let inside = [body(6, 1.7, 2.5, 0.5)];
    let hit = w
        .raycast_bodies(&inside, origin, east, 30.0, 0.0, None)
        .unwrap();
    assert_eq!(hit.distance, 0.0);
}
