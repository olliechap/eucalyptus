//! Fading by view (REND-59) of surfaces a material graph draws, on whatever adapter is present
//! (lavapipe in CI): opaque, masked and translucent. Returns early without an adapter.

use std::time::Duration;

use euc_materials::{
    standard_material, MaterialDomain, MaterialFeature, MaterialRuntime, MaterialSettings,
    PbrAlphaMode, PbrMaterialData,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    InstanceDesc, MeshData, Renderer, RendererDesc, View, ViewFade, ViewId, FLAG_NEAR_FADE,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

#[test]
fn graph_drawn_surfaces_fade_in_every_domain() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    for (domain, alpha_mode) in [
        (MaterialDomain::Surface, PbrAlphaMode::Opaque),
        (MaterialDomain::Masked, PbrAlphaMode::Mask(0.5)),
        (MaterialDomain::Translucent, PbrAlphaMode::Blend),
    ] {
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let settings = MaterialSettings {
            param_buffer_mb: 16,
            ..MaterialSettings::default()
        };
        let runtime = MaterialRuntime::new(&device, settings)
            .expect("runtime")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("materials");
        let data = PbrMaterialData {
            name: "glow".into(),
            emissive: [8.0, 0.0, 0.0],
            alpha_mode,
            ..PbrMaterialData::default()
        };
        let material = {
            let mut rt = runtime.lock().unwrap();
            rt.add_material(standard_material(domain)).unwrap();
            rt.add_instance(r.scene_mut(), data.to_instance().unwrap())
                .unwrap()
        };
        let meshes = r.scene_mut().meshes_mut();
        let mesh = meshes.upload(&device, &MeshData::cube(0.5)).unwrap();
        let mut desc = InstanceDesc::new(meshes.single(mesh).unwrap(), WorldPos::ORIGIN);
        desc.material = material;
        desc.scale = Vec3::new(1.0, 1.0, 0.1);
        let panel = r.scene_mut().spawn(desc).unwrap();
        runtime.lock().unwrap().wait_idle(Duration::from_secs(120));
        // The panel is a little over 2 m away: half way through the ramp.
        let view = View::perspective(ViewId(0), at(0.0, 0.0, 2.05), 1.0, SIZE, SIZE)
            .with_fade(ViewFade::near(1.0, 3.1));
        let mut glowing = |flags: u32| {
            r.scene_mut().set_flags(panel, flags).unwrap();
            r.render_and_capture(std::slice::from_ref(&view), ViewId(0))
                .unwrap();
            let image = r
                .render_and_capture(std::slice::from_ref(&view), ViewId(0))
                .unwrap()
                .to_rgba8()
                .unwrap();
            image.chunks(4).filter(|p| p[0] > 200).count()
        };
        let solid = glowing(0);
        assert!(solid > 300, "{domain:?}: {solid} pixels");
        let share = glowing(FLAG_NEAR_FADE) as f32 / solid as f32;
        assert!((0.35..0.65).contains(&share), "{domain:?}: {share} left");
        assert_eq!(device.take_validation_errors(), Vec::new());
    }
}
