//! NETC-15: lights are extracted at their drawn pose (`euc_physics::drawn_transform`), with
//! netcode's smoothing offset, never at the simulated one. Headless: `extract` needs no device.

use euc_ecs::{World, WorldDesc};
use euc_lighting::{
    AreaLight, DirectionalLight, LightCommon, LightDesc, LightingExtract, LightingFeature,
    PointLight, SpotLight,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{drawn_transform, VisualOffset, WorldTransform};
use euc_renderer::{RenderFeature, RenderWorld};

#[test]
fn lights_are_extracted_at_their_drawn_pose() {
    let mut world = World::new(WorldDesc::default());
    let sim = WorldTransform {
        position: WorldPos(DVec3::new(3.0, 2.0, -1.0)),
        rotation: Quat::from_axis_angle(Vec3::UP, 0.3),
    };
    let offset = VisualOffset {
        translation: Vec3::new(0.4, 0.0, -0.2),
        rotation: Quat::from_axis_angle(Vec3::UP, 0.5),
    };
    let common = LightCommon::default();
    let mut spawn = |insert: &dyn Fn(&mut World, euc_ecs::Entity)| {
        let e = world.spawn();
        world.insert(e, sim).unwrap();
        world.insert(e, offset).unwrap();
        insert(&mut world, e);
        e
    };
    let point = spawn(&|w, e| w.insert(e, PointLight::default()).unwrap());
    let spot = spawn(&|w, e| w.insert(e, SpotLight::default()).unwrap());
    let area = spawn(&|w, e| w.insert(e, AreaLight::default()).unwrap());
    let sun = spawn(&|w, e| w.insert(e, DirectionalLight::default()).unwrap());

    let mut feature = LightingFeature::new();
    let mut out = RenderWorld::new();
    feature.extract(&world, &mut out);
    let lights = &out.get::<LightingExtract>().expect("extracted").lights;
    let of = |e: euc_ecs::Entity| {
        lights
            .iter()
            .find(|(bits, _)| *bits == e.to_bits())
            .map(|(_, d)| *d)
            .expect("extracted")
    };
    let drawn = drawn_transform(&world, point).unwrap();
    assert_ne!(drawn, sim, "the offset moves the drawn pose");
    let cases: [(euc_ecs::Entity, LightDesc, LightDesc); 4] = [
        (
            point,
            LightDesc::from_point(&PointLight::default(), &common, drawn.position),
            LightDesc::from_point(&PointLight::default(), &common, sim.position),
        ),
        (
            spot,
            LightDesc::from_spot(
                &SpotLight::default(),
                &common,
                drawn.position,
                drawn.rotation,
            ),
            LightDesc::from_spot(&SpotLight::default(), &common, sim.position, sim.rotation),
        ),
        (
            area,
            LightDesc::from_area(
                &AreaLight::default(),
                &common,
                drawn.position,
                drawn.rotation,
            ),
            LightDesc::from_area(&AreaLight::default(), &common, sim.position, sim.rotation),
        ),
        (
            sun,
            LightDesc::from_directional(&DirectionalLight::default(), &common, drawn.rotation),
            LightDesc::from_directional(&DirectionalLight::default(), &common, sim.rotation),
        ),
    ];
    for (e, at_drawn, at_sim) in cases {
        assert_ne!(at_drawn, at_sim, "{e:?}: the test tells the two apart");
        assert_eq!(of(e), at_drawn, "{e:?}");
    }
}
