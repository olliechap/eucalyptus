//! A level bakes from its physics colliders the same as from its triangles.

#![cfg(feature = "physics")]

use euc_math::{Aabb, DVec3, Vec3, WorldPos};
use euc_nav::{AgentProfile, AreaId};
use euc_nav_build::test_maps;
use euc_nav_build::*;
use euc_physics::{BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, ShapeRef};

fn config() -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.2,
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    }
}

/// Where the level sits in the world.
const ORIGIN: WorldPos = WorldPos::ORIGIN;

fn world_of(map: &test_maps::TestMap) -> PhysicsWorld {
    world_at(map, ORIGIN)
}

fn world_at(map: &test_maps::TestMap, origin: WorldPos) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let body = world
        .create_body(&BodyDesc::new(BodyKind::Static, origin))
        .unwrap();
    // The floor is the map's first quad; every solid is a box collider.
    let g = &map.input.geometry;
    world
        .attach_collider(
            body,
            &ColliderDesc::new(ShapeRef::TriMesh {
                vertices: g.vertices[..4].to_vec(),
                indices: g.triangles[..2].to_vec(),
            }),
        )
        .unwrap();
    for (min, max) in &map.solids {
        let centre = (*min + *max) * 0.5;
        let b = world
            .create_body(&BodyDesc::new(BodyKind::Static, origin.offset(centre)))
            .unwrap();
        world
            .attach_collider(b, &ColliderDesc::new(ShapeRef::cuboid((*max - *min) * 0.5)))
            .unwrap();
    }
    world
}

fn bounds() -> Aabb {
    Aabb::from_min_max(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(41.0, 4.0, 25.0))
}

fn bytes(input: &NavInput) -> Vec<u8> {
    bake_level(input, WorldPos::ORIGIN, &AgentProfile::default(), &config())
        .unwrap()
        .into_mesh()
        .unwrap()
        .to_bytes()
}

#[test]
fn physics_source_bakes_same_as_triangles() {
    let map = test_maps::arena();
    let world = world_of(&map);
    let query = world.query();
    let source = PhysicsSource::new(&query, ORIGIN);
    let from_physics = NavInput::gather(&[&source], bounds());
    assert_eq!(
        from_physics.geometry.triangles.len(),
        map.input.geometry.triangles.len(),
        "a box collider gives the same twelve triangles as a box"
    );
    let from_triangles = NavInput::gather(&[&map.input], bounds());
    let expected = bytes(&map.input);
    assert_eq!(
        bytes(&from_triangles),
        expected,
        "the map is its own source"
    );
    assert_eq!(bytes(&from_physics), expected);
    // Far from the world origin the colliders sit in f32 metres from physics's own origin, so
    // corners move by a few hundredths of a millimetre: the mesh keeps its shape.
    let far = WorldPos(DVec3::new(1000.0, 20.0, -500.0));
    let moved = world_at(&map, far);
    let q = moved.query();
    let input = NavInput::gather(&[&PhysicsSource::new(&q, far)], bounds());
    let stats = |i: &NavInput| {
        bake_level(i, WorldPos::ORIGIN, &AgentProfile::default(), &config())
            .unwrap()
            .stats
    };
    let (got, want) = (stats(&input), stats(&map.input));
    assert_eq!(got.tiles, want.tiles);
    assert!(
        got.polys.abs_diff(want.polys) * 20 <= want.polys,
        "{got:?} {want:?}"
    );
    assert!(
        got.regions.abs_diff(want.regions) * 20 <= want.regions,
        "{got:?} {want:?}"
    );
    // Bounds that leave out the east half leave out its colliders' triangles.
    let west = Aabb::from_min_max(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(14.0, 4.0, 25.0));
    let part = NavInput::gather(&[&source], west);
    assert!(part.geometry.triangles.len() < from_physics.geometry.triangles.len());
}

#[test]
fn tags_mark_areas_and_trigger_volumes() {
    let map = test_maps::arena();
    let mut world = world_of(&map);
    let water = AreaId(3);
    let mud = AreaId(4);
    // A tagged slab and a trigger volume over the floor.
    let slab = world
        .create_body(&BodyDesc::new(
            BodyKind::Static,
            ORIGIN.offset(Vec3::new(5.0, 0.05, 5.0)),
        ))
        .unwrap();
    world
        .attach_collider(
            slab,
            &ColliderDesc {
                user_tag: 0b10,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.05, 1.0)))
            },
        )
        .unwrap();
    let pool = world
        .create_body(&BodyDesc::new(
            BodyKind::Static,
            ORIGIN.offset(Vec3::new(30.0, 0.5, 18.0)),
        ))
        .unwrap();
    world
        .attach_collider(
            pool,
            &ColliderDesc {
                sensor: true,
                user_tag: 0b100,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 2.0)))
            },
        )
        .unwrap();
    let query = world.query();
    let source = PhysicsSource {
        tag_areas: vec![(0b10, mud)],
        volume_tags: vec![(0b100, water)],
        ..PhysicsSource::new(&query, ORIGIN)
    };
    let input = NavInput::gather(&[&source], bounds());
    assert_eq!(
        input.geometry.areas.iter().filter(|a| **a == mud).count(),
        12
    );
    assert_eq!(input.volumes.len(), 1, "{:?}", input.volumes);
    let v = input.volumes[0];
    assert_eq!(v.area, water);
    assert!(
        (v.min - Vec3::new(28.0, 0.0, 16.0)).length() < 1e-3,
        "{v:?}"
    );
    assert!(
        (v.max - Vec3::new(32.0, 1.0, 20.0)).length() < 1e-3,
        "{v:?}"
    );
    // The trigger gives no triangles, and an untagged trigger gives no volume.
    let plain = NavInput::gather(&[&PhysicsSource::new(&query, ORIGIN)], bounds());
    assert!(plain.volumes.is_empty());
    assert_eq!(
        plain.geometry.triangles.len(),
        input.geometry.triangles.len()
    );
    // The marked input still bakes.
    bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
}

#[test]
fn tagged_ladder_colliders_become_ladder_links() {
    // A 3 m platform east of x = 12 and a ladder collider on its west face.
    let mut map = test_maps::TestMap::default();
    map.input.geometry.add_floor(0.0, 0.0, 30.0, 12.0, 0.0);
    let (min, max) = (Vec3::new(12.0, 0.0, 0.0), Vec3::new(24.0, 3.0, 12.0));
    map.input.geometry.add_box(min, max);
    map.solids.push((min, max));
    let mut world = world_of(&map);
    let ladder = world
        .create_body(&BodyDesc::new(
            BodyKind::Static,
            ORIGIN.offset(Vec3::new(11.75, 1.5, 5.5)),
        ))
        .unwrap();
    world
        .attach_collider(
            ladder,
            &ColliderDesc {
                user_tag: 0b1000,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.25, 1.5, 0.5)))
            },
        )
        .unwrap();
    let query = world.query();
    let untagged = NavInput::gather(&[&PhysicsSource::new(&query, ORIGIN)], bounds());
    assert!(untagged.ladders.is_empty());
    let source = PhysicsSource {
        ladder_tags: 0b1000,
        ..PhysicsSource::new(&query, ORIGIN)
    };
    let input = NavInput::gather(&[&source], bounds());
    assert_eq!(input.ladders.len(), 1);
    let mesh = bake_level(&input, ORIGIN, &AgentProfile::default(), &config())
        .unwrap()
        .into_mesh()
        .unwrap();
    let kinds: Vec<euc_nav::NavLinkKind> = mesh.links().filter(|l| l.2).map(|l| l.1.kind).collect();
    assert_eq!(kinds, [euc_nav::NavLinkKind::Ladder]);
}
