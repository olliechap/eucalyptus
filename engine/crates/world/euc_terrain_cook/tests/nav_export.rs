//! The nav integration test (TERR-11's gate): cooked terrain with a road and a footpath goes
//! into the navmesh builder as plain grids, and the baked mesh has the road and footpath as
//! their own areas, joined up across tiles and cells, at the height terrain samples.
//!
//! This test is the only place the two modules meet: it stands in for a world's nav cook,
//! which copies each `TerrainNavGrid` into a `HeightGrid` and maps terrain's areas to the
//! project's.

use euc_math::{Aabb, DVec3, Vec3, WorldPos};
use euc_nav::{AgentProfile, AreaId, NavMesh, QueryFilter};
use euc_nav_build::{bake_level, HeightGrid, NavBuildConfig, NavGeometrySource, NavInput};
use euc_terrain::{
    NavQuad, RoadProfile, SplineKind, SplinePoint, SplineRoad, Terrain, TerrainLayer,
    TerrainLayerId, TerrainNavArea, TerrainNavConfig, TerrainNavGrid,
};
use euc_terrain_cook::{RoadCurve, SourceLayer, SourceSet, SourceTile};
use euc_world::{CellId, GridDesc};

const GRASS: TerrainLayerId = TerrainLayerId(3);
const ASPHALT: TerrainLayerId = TerrainLayerId(20);
const PAVING: TerrainLayerId = TerrainLayerId(21);

// The project's nav areas, as a game would number them.
const NAV_ROAD: AreaId = AreaId(1);
const NAV_SIDEWALK: AreaId = AreaId(2);
const NAV_GRASS: AreaId = AreaId(3);
const NAV_WATER: AreaId = AreaId(4);

fn grid() -> GridDesc {
    // 16 leaf cells of 128 m: cell (8, 8) starts at the world origin.
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

fn layers() -> Vec<TerrainLayer> {
    let layer = |id, name, area, surface| {
        let mut layer = TerrainLayer::new(id, name, [0.5; 3]);
        layer.nav_area = area;
        layer.surface = surface;
        layer
    };
    vec![
        layer(GRASS, "grass", TerrainNavArea::Grass, 4),
        layer(ASPHALT, "asphalt", TerrainNavArea::Road, 1),
        layer(PAVING, "paving", TerrainNavArea::Sidewalk, 2),
    ]
}

fn spline(
    id: u32,
    kind: SplineKind,
    layer: TerrainLayerId,
    width_m: f32,
    side_m: f64,
) -> SplineRoad {
    // From west to east across cells (8, 8) and (9, 8), bending gently; `side_m` moves the
    // whole line towards +Z.
    let points = [
        (18.0, 38.0, 6.0),
        (90.0, 46.0, 7.5),
        (170.0, 60.0, 6.5),
        (238.0, 66.0, 8.0),
    ]
    .into_iter()
    .map(|(x, z, y)| SplinePoint {
        pos: WorldPos(DVec3::new(x, y, z + side_m)),
        width_m,
        bank_rad: 0.0,
    })
    .collect();
    SplineRoad {
        id,
        kind,
        points,
        profile: RoadProfile::flat(0.0),
        lanes: Vec::new(),
        surface_layer: layer,
        shoulder_layer: None,
        flatten_falloff_m: 3.0,
        priority: 0,
    }
}

/// Rolling grass over cells (8, 8) and (9, 8), with the road and the footpath cooked in.
fn cooked() -> (Terrain, RoadCurve, RoadCurve) {
    let tiles = [8u32, 9]
        .into_iter()
        .map(|cx| {
            let cell = CellId::new(0, cx, 8, 0).unwrap();
            let mut tile = SourceTile::from_fn(cell, 129, |i, j| {
                let x = (f64::from(cx) - 8.0) * 128.0 + i as f64;
                let z = j as f64;
                (7.0 + 1.5 * (x / 23.0).sin() + 1.2 * (z / 17.0).cos()) as f32
            });
            tile.layers.push(SourceLayer {
                id: GRASS,
                weights: vec![255; 129 * 129],
            });
            tile
        })
        .collect();
    let mut sources = SourceSet::new(grid(), tiles).unwrap();
    let road = RoadCurve::new(spline(1, SplineKind::Road, ASPHALT, 8.0, 0.0)).unwrap();
    // The footpath runs beside the road, its near edge 4 m from the road's.
    let path = RoadCurve::new(spline(2, SplineKind::Path, PAVING, 4.0, 10.0)).unwrap();
    sources.apply_roads(&[road.clone(), path.clone()]);
    let mut terrain = Terrain::new(grid());
    terrain.set_layers(layers()).unwrap();
    for tile in sources.cook_all().unwrap() {
        terrain.insert_tile(tile).unwrap();
    }
    (terrain, road, path)
}

/// What a world's nav cook does with a terrain grid: place it in the bake's metres and give
/// each quad the project's area. Steep ground keeps its area here; the bake's own slope
/// filter decides what an agent can stand on.
fn height_grid(nav: &TerrainNavGrid, bake_origin: WorldPos) -> HeightGrid {
    let areas = nav
        .quads
        .iter()
        .map(|quad: &NavQuad| match quad.area() {
            None => AreaId::NULL,
            Some(TerrainNavArea::Ground) => AreaId::WALKABLE,
            Some(TerrainNavArea::Road) => NAV_ROAD,
            Some(TerrainNavArea::Sidewalk) => NAV_SIDEWALK,
            Some(TerrainNavArea::Grass) => NAV_GRASS,
            Some(TerrainNavArea::Water) => NAV_WATER,
        })
        .collect();
    HeightGrid::new(
        nav.origin.relative_to(bake_origin),
        nav.spacing_m,
        u32::from(nav.resolution),
        nav.heights.clone(),
        areas,
    )
    .unwrap()
}

fn nav_input(terrain: &Terrain) -> NavInput {
    let grids: Vec<HeightGrid> = terrain
        .resident_cells()
        .into_iter()
        .map(|cell| {
            let nav = terrain
                .nav_grid(cell, &TerrainNavConfig::default())
                .unwrap();
            height_grid(&nav, WorldPos::ORIGIN)
        })
        .collect();
    let sources: Vec<&dyn NavGeometrySource> =
        grids.iter().map(|g| g as &dyn NavGeometrySource).collect();
    let all = Aabb::from_min_max(
        Vec3::new(-10.0, -100.0, -10.0),
        Vec3::new(300.0, 100.0, 200.0),
    );
    NavInput::gather(&sources, all)
}

fn config() -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.3,
        ..NavBuildConfig::default()
    }
}

/// The share of `curve`'s stations, away from its ends, whose nearest polygon is of `area`,
/// and the greatest height difference between those polygons and the terrain.
fn on_area(mesh: &NavMesh, terrain: &Terrain, curve: &RoadCurve, area: AreaId) -> (f64, f64) {
    let layer = AgentProfile::default().layer;
    let (mut probes, mut hits, mut worst) = (0, 0, 0.0f64);
    for station in curve.stations() {
        if station.s_m < 6.0 || station.s_m > curve.length_m() - 6.0 {
            continue;
        }
        probes += 1;
        let ground = terrain.sample(station.pos);
        let at = WorldPos(DVec3::new(
            station.pos.0.x,
            ground.height_m,
            station.pos.0.z,
        ));
        let Some((poly, _)) =
            mesh.nearest_poly(layer, at, Vec3::new(0.3, 2.0, 0.3), &QueryFilter::default())
        else {
            continue;
        };
        if mesh.area_at(poly) == area {
            hits += 1;
        }
        if let Some(height) = mesh.poly_height(poly, at) {
            worst = worst.max((height - ground.height_m).abs());
        }
    }
    assert!(probes > 100, "{probes} probes");
    (f64::from(hits) / f64::from(probes), worst)
}

#[test]
fn a_road_through_terrain_bakes_with_its_areas() {
    let (terrain, road, path) = cooked();
    let input = nav_input(&terrain);
    // Two tiles of 128 by 128 quads, two triangles each.
    assert_eq!(input.geometry.triangles.len(), 2 * 128 * 128 * 2);
    let profile = AgentProfile::default();
    let baked = bake_level(&input, WorldPos::ORIGIN, &profile, &config()).unwrap();
    // 32 m nav tiles: 8 by 4 over the two cells.
    assert_eq!(baked.tiles.len(), 32);
    let mesh = baked.into_mesh().unwrap();

    let (road_share, road_error) = on_area(&mesh, &terrain, &road, NAV_ROAD);
    assert!(road_share >= 0.99, "road area on {road_share} of probes");
    let (path_share, path_error) = on_area(&mesh, &terrain, &path, NAV_SIDEWALK);
    assert!(
        path_share >= 0.99,
        "sidewalk area on {path_share} of probes"
    );
    // The mesh lies on the terrain: within the bake's voxel height and detail error.
    assert!(road_error < 0.3, "{road_error}");
    assert!(path_error < 0.3, "{path_error}");

    // Open ground is grass.
    let layer = profile.layer;
    let extents = Vec3::new(0.5, 2.0, 0.5);
    let field = WorldPos(DVec3::new(60.0, 0.0, 110.0));
    let field = WorldPos(DVec3::new(60.0, terrain.sample(field).height_m, 110.0));
    let (poly, _) = mesh
        .nearest_poly(layer, field, extents, &QueryFilter::default())
        .unwrap();
    assert_eq!(mesh.area_at(poly), NAV_GRASS);
    assert_eq!(terrain.surface_at(field), Some(4));

    // The road is one strip from end to end, across nav tiles and the cell edge at x = 128:
    // a walker allowed on nothing but road gets along it.
    let stations = road.stations();
    let end = |station: &euc_terrain_cook::Station| {
        let ground = terrain.sample(station.pos);
        WorldPos(DVec3::new(
            station.pos.0.x,
            ground.height_m,
            station.pos.0.z,
        ))
    };
    let (from, to) = (end(&stations[8]), end(&stations[stations.len() - 9]));
    assert!(from.0.x < 128.0 && to.0.x > 128.0);
    assert_eq!(terrain.surface_at(from), Some(1));
    let road_only = QueryFilter {
        include: 1 << NAV_ROAD.0,
        ..QueryFilter::default()
    };
    mesh.find_path(layer, from, to, extents, &road_only)
        .expect("a path along the road");
    // And so does anyone, from the field to the far end of the footpath.
    let stations = path.stations();
    let far = end(&stations[stations.len() - 9]);
    assert_eq!(terrain.surface_at(far), Some(2));
    mesh.find_path(layer, field, far, extents, &QueryFilter::default())
        .expect("a path from the field to the footpath");
}

#[test]
fn the_export_is_the_same_twice() {
    let (first, _, _) = cooked();
    let (second, _, _) = cooked();
    let config = TerrainNavConfig::default();
    for cell in first.resident_cells() {
        let (a, b) = (
            first.nav_grid(cell, &config).unwrap(),
            second.nav_grid(cell, &config).unwrap(),
        );
        assert_eq!(a, b);
        // Tiles that share an edge export the same heights along it.
        if cell.x() == 8 {
            let east = CellId::new(0, 9, cell.y(), 0).unwrap();
            let e = first.nav_grid(east, &config).unwrap();
            for j in 0..129 {
                let west_height = a.origin.0.y + f64::from(a.heights[j * 129 + 128]);
                let east_height = e.origin.0.y + f64::from(e.heights[j * 129]);
                assert_eq!(west_height, east_height, "row {j}");
            }
        }
    }
    assert_eq!(nav_input(&first), nav_input(&second));
}
