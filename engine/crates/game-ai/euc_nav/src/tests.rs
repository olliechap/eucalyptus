use std::sync::Arc;

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};

use crate::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn key() -> NavTileKey {
    NavTileKey {
        x: 0,
        z: 0,
        layer: NavLayer(0),
    }
}

fn config() -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.25,
        voxel_height_m: 0.1,
        ..NavBuildConfig::default()
    }
}

fn floor(geo: &mut NavGeometry, x0: f32, z0: f32, x1: f32, z1: f32, y: f32) {
    geo.add_quad(v(x0, y, z0), v(x0, y, z1), v(x1, y, z1), v(x1, y, z0));
}

fn mesh_of(geo: &NavGeometry, origin: WorldPos) -> NavMesh {
    let tile = bake_tile(geo, origin, key(), &AgentProfile::default(), &config()).unwrap();
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(tile)).unwrap();
    mesh
}

/// A 20 m ground floor; a deck at 3 m over its west part; a walkable ramp up to the deck at
/// the south edge and a too-steep one at the north edge.
fn two_levels() -> NavGeometry {
    let mut geo = NavGeometry::default();
    floor(&mut geo, 0.0, 0.0, 20.0, 20.0, 0.0);
    floor(&mut geo, 0.0, 0.0, 8.0, 20.0, 3.0);
    // 3 m over 8 m: about 21 degrees.
    geo.add_quad(
        v(8.0, 3.0, 0.0),
        v(8.0, 3.0, 4.0),
        v(16.0, 0.0, 4.0),
        v(16.0, 0.0, 0.0),
    );
    // 3 m over 1.5 m: about 63 degrees.
    geo.add_quad(
        v(8.0, 3.0, 16.0),
        v(8.0, 3.0, 20.0),
        v(9.5, 0.0, 20.0),
        v(9.5, 0.0, 16.0),
    );
    geo
}

const NEAR: Vec3 = Vec3 {
    x: 0.5,
    y: 0.5,
    z: 0.5,
};

#[test]
fn bake_keeps_both_levels_and_drops_the_steep_ramp() {
    let mesh = mesh_of(&two_levels(), WorldPos::ORIGIN);
    let filter = QueryFilter::default();
    let layer = NavLayer(0);
    let (deck, on_deck) = mesh
        .nearest_poly(layer, wp(4.0, 3.0, 10.0), NEAR, &filter)
        .unwrap();
    let (under, below) = mesh
        .nearest_poly(layer, wp(4.0, 0.0, 10.0), NEAR, &filter)
        .unwrap();
    assert!((on_deck.0.y - 3.0).abs() < 0.25, "{on_deck:?}");
    assert!(below.0.y.abs() < 0.25, "{below:?}");
    assert_ne!(deck, under);
    // Both levels join through the gentle ramp.
    assert!(mesh.may_reach(deck, under));
    // Nothing walkable on the steep ramp's face.
    assert!(mesh
        .nearest_poly(layer, wp(8.75, 1.5, 18.0), v(0.3, 0.3, 0.3), &filter)
        .is_none());
    // The ramp itself is walkable halfway up.
    let (_, mid) = mesh
        .nearest_poly(layer, wp(12.0, 1.5, 2.0), NEAR, &filter)
        .unwrap();
    assert!((mid.0.y - 1.5).abs() < 0.3, "{mid:?}");
}

#[test]
fn path_climbs_the_walkable_ramp() {
    let mesh = mesh_of(&two_levels(), WorldPos::ORIGIN);
    let path = mesh
        .find_path(
            NavLayer(0),
            wp(18.0, 0.0, 18.0),
            wp(4.0, 3.0, 18.0),
            NEAR,
            &QueryFilter::default(),
        )
        .unwrap();
    let points = path.waypoints();
    assert!((points[0].0.y).abs() < 0.25);
    assert!((points[points.len() - 1].0.y - 3.0).abs() < 0.25);
    // It goes round by the south ramp, not up the steep north one.
    assert!(
        points.iter().any(|p| p.0.z < 4.5 && p.0.x > 8.0),
        "{points:?}"
    );
    assert!(path.length_m() > 25.0);
    assert!(path.is_valid(&mesh));
}

#[test]
fn path_goes_around_an_obstacle() {
    let mut geo = NavGeometry::default();
    floor(&mut geo, 0.0, 0.0, 20.0, 20.0, 0.0);
    geo.add_box(v(8.0, 0.0, 4.0), v(12.0, 1.5, 16.0));
    let origin = wp(1000.0, 50.0, -2000.0);
    let mesh = mesh_of(&geo, origin);
    let from = origin.offset(v(10.0, 0.0, 1.0));
    let to = origin.offset(v(10.0, 0.0, 19.0));
    let path = mesh
        .find_path(NavLayer(0), from, to, NEAR, &QueryFilter::default())
        .unwrap();
    let points: Vec<Vec3> = path
        .waypoints()
        .iter()
        .map(|p| p.relative_to(origin))
        .collect();
    assert!(points.len() >= 4, "{points:?}");
    // No leg cuts through the block, and corners keep the agent radius.
    for leg in points.windows(2) {
        for k in 0..=20 {
            let p = leg[0].lerp(leg[1], k as f32 / 20.0);
            let inside = p.x > 8.0 - 0.3 && p.x < 12.0 + 0.3 && p.z > 4.0 - 0.3 && p.z < 16.0 + 0.3;
            assert!(!inside, "{p:?} in {points:?}");
        }
    }
    // String pulling hugs the block: well under the polygon-centre route.
    let len = path.length_m();
    assert!(len > 18.0 && len < 24.0, "{len}");
    // The block's top is its own island.
    let filter = QueryFilter::default();
    let (top, _) = mesh
        .nearest_poly(
            NavLayer(0),
            origin.offset(v(10.0, 1.5, 10.0)),
            NEAR,
            &filter,
        )
        .unwrap();
    let (start, _) = mesh.nearest_poly(NavLayer(0), from, NEAR, &filter).unwrap();
    assert!(!mesh.may_reach(top, start));
    assert_eq!(
        mesh.find_path(
            NavLayer(0),
            from,
            origin.offset(v(10.0, 1.5, 10.0)),
            NEAR,
            &filter
        ),
        Err(PathFailure::Unreachable)
    );
}

#[test]
fn radius_and_height_shape_the_mesh() {
    let mut geo = NavGeometry::default();
    floor(&mut geo, 0.0, 0.0, 10.0, 10.0, 0.0);
    // A 1.2 m high table: too low to walk under for a 1.8 m agent.
    floor(&mut geo, 3.0, 3.0, 7.0, 7.0, 1.2);
    let mesh = mesh_of(&geo, WorldPos::ORIGIN);
    let filter = QueryFilter::default();
    let under = mesh.nearest_poly(NavLayer(0), wp(5.0, 0.0, 5.0), v(0.3, 0.3, 0.3), &filter);
    assert!(under.is_none());
    // The floor edge is eroded by the radius.
    assert!(mesh
        .nearest_poly(NavLayer(0), wp(0.1, 0.0, 5.0), v(0.2, 0.3, 0.2), &filter)
        .is_none());
    assert!(mesh
        .nearest_poly(NavLayer(0), wp(0.8, 0.0, 5.0), v(0.2, 0.3, 0.2), &filter)
        .is_some());
}

#[test]
fn merged_and_cell_modes_agree_on_reach() {
    let geo = two_levels();
    let merged = bake_tile(
        &geo,
        WorldPos::ORIGIN,
        key(),
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    let cells = bake_tile(
        &geo,
        WorldPos::ORIGIN,
        key(),
        &AgentProfile::default(),
        &NavBuildConfig {
            mode: PolyMode::Cells,
            ..config()
        },
    )
    .unwrap();
    assert!(merged.poly_count() * 10 < cells.poly_count());
    assert_eq!(merged.component_count(), cells.component_count());
}

#[test]
fn baked_mesh_saves_and_loads() {
    let mesh = mesh_of(&two_levels(), wp(5.0, 0.0, 5.0));
    let bytes = mesh.to_bytes();
    assert_eq!(&bytes[..4], b"MNAV");
    let loaded = NavMesh::from_bytes(&bytes).unwrap();
    let a = mesh.tile(key()).unwrap();
    let b = loaded.tile(key()).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.content_hash(), b.content_hash());
    let filter = QueryFilter::default();
    let route = |m: &NavMesh| {
        m.find_path(
            NavLayer(0),
            wp(23.0, 0.0, 23.0),
            wp(9.0, 3.0, 23.0),
            NEAR,
            &filter,
        )
        .unwrap()
    };
    assert_eq!(route(&mesh), route(&loaded));

    let dir = std::env::temp_dir().join(format!("euc_nav_test_{}.mnav", std::process::id()));
    mesh.save(&dir).unwrap();
    assert_eq!(NavMesh::load(&dir).unwrap().to_bytes(), bytes);
    let _ = std::fs::remove_file(&dir);

    // Damaged files are refused, never a panic.
    for cut in [0, 3, 10, 40, bytes.len() / 2, bytes.len() - 1] {
        assert!(NavMesh::from_bytes(&bytes[..cut]).is_err());
    }
    let mut newer = bytes.clone();
    newer[4] = 9;
    assert_eq!(
        NavMesh::from_bytes(&newer).unwrap_err(),
        NavError::BadVersion(9)
    );
    let mut flipped = bytes.clone();
    for i in (0..flipped.len()).step_by(7) {
        flipped[i] ^= 0x5a;
        let _ = NavMesh::from_bytes(&flipped);
    }
}

#[test]
fn bakes_are_deterministic() {
    let a = bake_tile(
        &two_levels(),
        WorldPos::ORIGIN,
        key(),
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    let b = bake_tile(
        &two_levels(),
        WorldPos::ORIGIN,
        key(),
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    assert_eq!(a.content_hash(), b.content_hash());
}

#[test]
fn random_points_are_reachable_and_seeded() {
    let mesh = mesh_of(&two_levels(), WorldPos::ORIGIN);
    let filter = QueryFilter::default();
    let centre = wp(14.0, 0.0, 10.0);
    let (start, _) = mesh
        .nearest_poly(NavLayer(0), centre, NEAR, &filter)
        .unwrap();
    let mut rng = Rng::stream(3, StreamId::from_name("crowd"));
    let mut points = Vec::new();
    for _ in 0..50 {
        let (poly, p) = mesh
            .random_point(NavLayer(0), centre, 5.0, &filter, &mut rng)
            .unwrap();
        assert!(mesh.may_reach(start, poly));
        let dx = p.0.x - 14.0;
        let dz = p.0.z - 10.0;
        assert!((dx * dx + dz * dz).sqrt() <= 5.0 + 1e-3);
        let (_, snapped) = mesh.nearest_poly(NavLayer(0), p, NEAR, &filter).unwrap();
        assert!(snapped.distance(p) < 0.05);
        points.push(p);
    }
    let mut again = Rng::stream(3, StreamId::from_name("crowd"));
    let first = mesh.random_point(NavLayer(0), centre, 5.0, &filter, &mut again);
    assert_eq!(first.map(|f| f.1), Some(points[0]));
}

#[test]
fn bad_input_is_refused() {
    let geo = NavGeometry {
        vertices: vec![v(0.0, 0.0, 0.0)],
        triangles: vec![[0, 1, 2]],
    };
    let profile = AgentProfile::default();
    assert!(matches!(
        bake_tile(&geo, WorldPos::ORIGIN, key(), &profile, &config()),
        Err(NavError::BadGeometry(_))
    ));
    assert_eq!(
        bake_tile(
            &NavGeometry::default(),
            WorldPos::ORIGIN,
            key(),
            &profile,
            &config()
        ),
        Err(NavError::EmptyGeometry)
    );
    let flat = AgentProfile {
        max_slope_rad: 2.0,
        ..AgentProfile::default()
    };
    assert!(bake_tile(&two_levels(), WorldPos::ORIGIN, key(), &flat, &config()).is_err());
    let mut mesh = mesh_of(&two_levels(), WorldPos::ORIGIN);
    let (stale, _) = mesh
        .nearest_poly(
            NavLayer(0),
            wp(4.0, 0.0, 10.0),
            NEAR,
            &QueryFilter::default(),
        )
        .unwrap();
    mesh.remove_tile(key()).unwrap();
    assert_eq!(mesh.area_at(stale), AreaId::NULL);
    assert!(!mesh.may_reach(stale, stale));
}
