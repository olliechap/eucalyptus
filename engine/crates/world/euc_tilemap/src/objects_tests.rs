//! TILE-02 tests: object layers on a map, their lookups and areas, and solid objects fed to a
//! collision world. Every map is generated here; kinds and keys are made up for the tests.

use euc_math::Vec2;

use crate::{
    CellClass, CellClasses, CellGrid, CollisionWorld, MapObject, ObjectLayer, ObjectPlacement,
    ObjectShape, PropertyValue, TileMap, TilemapError,
};

const OPEN: u8 = 0;
const WALL: u8 = 1;

fn rect(id: u32, kind: &str, x: f32, y: f32, w: f32, h: f32) -> MapObject {
    MapObject::new(
        id,
        kind,
        x,
        y,
        ObjectShape::Rect {
            width: w,
            height: h,
        },
    )
}

fn poly(id: u32, kind: &str, x: f32, y: f32, points: &[(f32, f32)]) -> MapObject {
    MapObject::new(
        id,
        kind,
        x,
        y,
        ObjectShape::Polygon {
            points: points.to_vec(),
        },
    )
}

/// Two layers: markers (a point, a rotated area, an L-shaped area) and walls (a solid
/// rectangle, a solid L polygon, a see-through solid rectangle).
fn map() -> TileMap {
    let mut map = TileMap::new();
    let mut walls = ObjectLayer::new("walls", 0);
    let mut wall = rect(10, "wall", 32.0, 0.0, 16.0, 64.0);
    wall.solid = true;
    walls.objects.push(wall);
    let mut ell = poly(
        11,
        "wall",
        64.0,
        64.0,
        &[
            (0.0, 0.0),
            (64.0, 0.0),
            (64.0, 16.0),
            (16.0, 16.0),
            (16.0, 64.0),
            (0.0, 64.0),
        ],
    );
    ell.solid = true;
    walls.objects.push(ell);
    let mut glass = rect(12, "window", 0.0, 96.0, 32.0, 8.0);
    glass.solid = true;
    glass.blocks_rays = false;
    walls.objects.push(glass);
    map.push_objects(walls);

    let mut marks = ObjectLayer::new("marks", -1);
    let mut start = MapObject::new(1, "start", 8.0, 8.0, ObjectShape::Point);
    start.name = "first".into();
    start
        .properties
        .insert("facing".into(), PropertyValue::Text("down".into()));
    marks.objects.push(start);
    let mut zone = rect(2, "zone", 100.0, 100.0, 20.0, 10.0);
    zone.rotation = std::f32::consts::FRAC_PI_2;
    zone.name = "turned".into();
    zone.properties
        .insert("leads_to".into(), PropertyValue::Object(1));
    zone.properties
        .insert("weight".into(), PropertyValue::Float(0.25));
    zone.properties
        .insert("count".into(), PropertyValue::Int(-3));
    zone.properties
        .insert("on".into(), PropertyValue::Bool(true));
    marks.objects.push(zone);
    marks.objects.push(poly(
        3,
        "zone",
        200.0,
        0.0,
        &[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 10.0),
            (10.0, 10.0),
            (10.0, 40.0),
            (0.0, 40.0),
        ],
    ));
    marks
        .objects
        .push(MapObject::new(4, "start", 300.0, 8.0, ObjectShape::Point));
    map.push_objects(marks);
    map
}

/// A 16 x 16 metre open world with 1 m cells; the map is at 16 pixels to the metre.
fn world() -> CollisionWorld {
    let mut classes = CellClasses::new();
    classes.set(OPEN, CellClass::OPEN);
    CollisionWorld::single(classes, 1.0, CellGrid::filled(16, 16, OPEN), WALL)
}

fn place() -> ObjectPlacement {
    ObjectPlacement::new(1.0 / 16.0, Vec2::ZERO)
}

#[test]
fn object_layers_round_trip_through_ron_with_defaults() {
    let map = map();
    map.validate().unwrap();
    let text = ron::to_string(&map).unwrap();
    let back: TileMap = ron::from_str(&text).unwrap();
    assert_eq!(back, map);
    // A hand-written object takes the defaults: no name or kind, no rotation, not solid,
    // blocking rays when made solid, no properties.
    let layer: ObjectLayer = ron::from_str(
        "(name: \"a\", objects: [(id: 7, x: 1.5, y: 2.0, shape: Rect(width: 3.0, height: 4.0))])",
    )
    .unwrap();
    let object = &layer.objects[0];
    assert_eq!(layer.order, 0);
    assert_eq!(object.kind, "");
    assert_eq!(object.rotation, 0.0);
    assert!(!object.solid && object.blocks_rays && object.properties.is_empty());
}

#[test]
fn a_map_saved_without_objects_reads_back() {
    let bare: TileMap = ron::from_str("(layers: [])").unwrap();
    assert!(bare.objects.is_empty());
    assert_eq!(bare.next_object_id(), 1);
    bare.validate().unwrap();
}

#[test]
fn ids_must_be_unique_across_the_map() {
    let mut map = map();
    assert_eq!(map.next_object_id(), 13);
    map.objects[0]
        .objects
        .push(MapObject::new(3, "copy", 0.0, 0.0, ObjectShape::Point));
    assert!(matches!(map.validate(), Err(TilemapError::Object(_))));
    let mut world = world();
    assert!(map.add_solids(&mut world, place()).is_err());
}

#[test]
fn objects_are_found_by_id_name_and_kind() {
    let map = map();
    // Layers are kept in order: "marks" (-1) before "walls" (0), though pushed later.
    let names: Vec<_> = map.objects.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["marks", "walls"]);
    assert_eq!(map.object(11).unwrap().kind, "wall");
    assert!(map.object(99).is_none());
    assert_eq!(map.object_named("turned").unwrap().id, 2);
    assert!(map.object_named("nobody").is_none());
    let starts: Vec<_> = map.objects_of_kind("start").map(|o| o.id).collect();
    assert_eq!(starts, [1, 4]);
    assert_eq!(
        map.object(1).unwrap().property("facing"),
        Some(&PropertyValue::Text("down".into()))
    );
    assert_eq!(
        map.object_layer("marks")
            .unwrap()
            .get(2)
            .unwrap()
            .property("leads_to"),
        Some(&PropertyValue::Object(1))
    );
    let mut map = map;
    map.objects[0].get_mut(4).unwrap().x = 5.0;
    assert_eq!(map.object(4).unwrap().x, 5.0);
}

#[test]
fn areas_hold_points_after_rotation() {
    let map = map();
    let marks = map.object_layer("marks").unwrap();
    // The 20 x 10 rectangle at (100, 100) turned a quarter clockwise on screen covers x 90 to
    // 100 and y 100 to 120.
    let zone = marks.get(2).unwrap();
    let b = zone.bounds();
    assert!(
        (b[0] - 90.0).abs() < 1e-4 && (b[2] - 100.0).abs() < 1e-4,
        "{b:?}"
    );
    assert!(
        (b[1] - 100.0).abs() < 1e-4 && (b[3] - 120.0).abs() < 1e-4,
        "{b:?}"
    );
    assert!(zone.contains((95.0, 115.0)));
    assert!(
        !zone.contains((105.0, 105.0)),
        "where it was before turning"
    );
    // Edges count.
    assert!(zone.contains((100.0, 100.0)));
    // The L holds its arms and corner but not the notch.
    let ell = marks.get(3).unwrap();
    assert!(ell.contains((235.0, 5.0)) && ell.contains((205.0, 35.0)));
    assert!(!ell.contains((230.0, 30.0)));
    assert!(
        ell.contains((210.0, 10.0)),
        "the inner corner is on an edge"
    );
    // A point holds nothing; objects_at lists the areas in layer order.
    assert!(!marks.get(1).unwrap().contains((8.0, 8.0)));
    let found: Vec<_> = marks.objects_at((205.0, 5.0)).map(|o| o.id).collect();
    assert_eq!(found, [3]);
    assert_eq!(marks.objects_at((8.0, 8.0)).count(), 0);
    // The outline of a rectangle runs from the anchor clockwise on screen.
    let plain = rect(5, "", 1.0, 2.0, 3.0, 4.0);
    assert_eq!(
        plain.outline(),
        [(1.0, 2.0), (4.0, 2.0), (4.0, 6.0), (1.0, 6.0)]
    );
}

#[test]
fn solid_rectangles_and_polygons_become_blockers() {
    let map = map();
    let mut world = world();
    let blockers = map.add_solids(&mut world, place()).unwrap();
    // One box for the wall and the window, two convex pieces for the L.
    assert_eq!(blockers.len(), 3);
    assert_eq!(blockers.get(10).len(), 1);
    assert_eq!(blockers.get(11).len(), 2);
    assert_eq!(blockers.get(12).len(), 1);
    assert!(blockers.get(1).is_empty());
    let ids: Vec<_> = blockers.iter().map(|(id, _)| id).collect();
    assert_eq!(ids, [10, 11, 12]);
    // The wall spans x 2 to 3 m: a ray along y = 1 m stops at its face.
    let hit = world
        .raycast(Vec2::new(0.5, 1.0), Vec2::new(1.0, 0.0), 10.0)
        .unwrap();
    assert!((hit.distance - 1.5).abs() < 1e-5, "{hit:?}");
    // The L covers (4, 4) to (8, 5) and (4, 4) to (5, 8) in metres: cells under its arms have
    // no path, the notch is open.
    assert_eq!(world.path_cost((6, 4)), None);
    assert_eq!(world.path_cost((4, 6)), None);
    assert_eq!(world.path_cost((6, 6)), Some(1.0));
    // A circle dropped into the notch's corner stays out of both arms.
    let moved = world.move_circle(Vec2::new(6.5, 6.5), 0.4, Vec2::new(-2.0, -2.0));
    assert!(moved.blocked);
    assert!(
        moved.pos.x >= 5.4 - 1e-3 && moved.pos.y >= 5.4 - 1e-3,
        "{moved:?}"
    );
}

#[test]
fn non_solid_objects_add_nothing() {
    let mut map = map();
    for object in map.objects.iter_mut().flat_map(|l| &mut l.objects) {
        object.solid = false;
    }
    let mut world = world();
    let blockers = map.add_solids(&mut world, place()).unwrap();
    assert!(blockers.is_empty());
    assert!(world
        .raycast(Vec2::new(0.5, 1.0), Vec2::new(1.0, 0.0), 10.0)
        .is_none());
}

#[test]
fn a_see_through_solid_stops_moves_not_rays() {
    let map = map();
    let mut world = world();
    map.add_solids(&mut world, place()).unwrap();
    // The window spans x 0 to 2, y 6 to 6.5 m.
    assert!(world.line_of_sight(Vec2::new(1.0, 5.0), Vec2::new(1.0, 7.5)));
    let moved = world.move_circle(Vec2::new(1.0, 5.0), 0.3, Vec2::new(0.0, 2.5));
    assert!(moved.blocked && moved.pos.y < 6.0, "{moved:?}");
}

#[test]
fn opening_a_door_removes_its_blockers() {
    let map = map();
    let mut world = world();
    let mut blockers = map.add_solids(&mut world, place()).unwrap();
    let ray =
        |world: &CollisionWorld| world.raycast(Vec2::new(0.5, 1.0), Vec2::new(1.0, 0.0), 10.0);
    assert!(ray(&world).is_some());
    assert!(blockers.remove_object(&mut world, 10));
    assert!(ray(&world).is_none());
    assert!(!blockers.remove_object(&mut world, 10), "already open");
    assert_eq!(world.path_cost((6, 4)), None);
    blockers.remove_all(&mut world);
    assert!(blockers.is_empty());
    assert_eq!(world.path_cost((6, 4)), Some(1.0));
}

#[test]
fn a_bad_solid_object_adds_no_blockers() {
    let check = |map: &TileMap| {
        let mut world = world();
        assert!(map.add_solids(&mut world, place()).is_err());
        // Nothing was added: the wall's ray passes.
        assert!(world
            .raycast(Vec2::new(0.5, 1.0), Vec2::new(1.0, 0.0), 10.0)
            .is_none());
    };
    let mut bowtie = map();
    bowtie.objects[1].objects.push({
        let mut o = poly(
            20,
            "",
            0.0,
            0.0,
            &[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)],
        );
        o.solid = true;
        o
    });
    check(&bowtie);
    let mut flat = map();
    flat.objects[1].objects.push({
        let mut o = rect(21, "", 0.0, 0.0, 0.0, 10.0);
        o.solid = true;
        o
    });
    check(&flat);
    let mut point = map();
    point.objects[0].objects[0].solid = true;
    check(&point);
    let mut nan = map();
    nan.objects[1].objects[0].rotation = f32::NAN;
    check(&nan);
    // A bad placement too.
    let mut world = world();
    assert!(map()
        .add_solids(&mut world, ObjectPlacement::new(0.0, Vec2::ZERO))
        .is_err());
    assert!(map()
        .add_solids(
            &mut world,
            ObjectPlacement::new(1.0, Vec2::new(f32::NAN, 0.0))
        )
        .is_err());
    // A zero-size rectangle that is not solid is a fine marker.
    let mut marker = map();
    marker.objects[0]
        .objects
        .push(rect(22, "", 0.0, 0.0, 0.0, 0.0));
    marker.validate().unwrap();
}

#[test]
fn placement_scales_and_offsets() {
    let mut map = TileMap::new();
    let mut layer = ObjectLayer::new("walls", 0);
    let mut turned = rect(1, "", 10.0, 10.0, 20.0, 10.0);
    turned.rotation = std::f32::consts::FRAC_PI_2;
    turned.solid = true;
    layer.objects.push(turned);
    map.push_objects(layer);
    let mut world = world();
    // 10 pixels to the metre, shifted 2 m right and 1 m down.
    map.add_solids(&mut world, ObjectPlacement::new(0.1, Vec2::new(2.0, 1.0)))
        .unwrap();
    // In pixels the box covers x 0 to 10 and y 10 to 30; in metres x 2 to 3, y 2 to 4.
    let down = world
        .raycast(Vec2::new(2.5, 0.5), Vec2::new(0.0, 1.0), 10.0)
        .unwrap();
    assert!((down.distance - 1.5).abs() < 1e-4, "{down:?}");
    let right = world
        .raycast(Vec2::new(0.5, 3.0), Vec2::new(1.0, 0.0), 10.0)
        .unwrap();
    assert!((right.distance - 1.5).abs() < 1e-4, "{right:?}");
    assert!(world
        .raycast(Vec2::new(3.5, 0.5), Vec2::new(0.0, 1.0), 10.0)
        .is_none());
}
