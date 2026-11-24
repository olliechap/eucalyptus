//! Masked shadows (MAT-01) on whatever adapter is present (lavapipe in CI): a masked panel
//! casts a cut-out shadow into lighting's shadow maps. Each test returns early without an
//! adapter.

use std::time::Duration;

use euc_lighting::units::luminance;
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings, SkyLight,
    LIT_HDR,
};
use euc_materials::material::ALPHA_CUTOFF;
use euc_materials::{
    standard_material, MaterialDomain, MaterialFeature, MaterialRuntime, MaterialSettings,
    ParameterValue, PbrAlphaMode, PbrMaterialData, SharedRuntime,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, MaterialId, MaterialParams, MeshData, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 32;
const WAIT: Duration = Duration::from_secs(120);

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Scene {
    r: Renderer,
    runtime: SharedRuntime,
    lighting: LightingHandle,
    cube: GeometryId,
}

impl Scene {
    /// A floor lit by a sun travelling down and towards +X, direct light only.
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                param_buffer_mb: 16,
                ..MaterialSettings::default()
            },
        )
        .expect("runtime")
        .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("materials");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.request_capture(&[LIT_HDR]);
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            ..LightingSettings::default()
        });
        let e = 45f32.to_radians();
        lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(e.cos(), -e.sin(), 0.0), 20_000.0),
        );
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [10.0; 3],
            lower_hemisphere_color: [10.0; 3],
        });
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        let mut s = Self {
            r,
            runtime,
            lighting,
            cube,
        };
        let floor = s.r.scene_mut().add_material(MaterialParams {
            base_color: [0.5, 0.5, 0.5, 1.0],
            roughness: 1.0,
            ..MaterialParams::default()
        });
        s.add_box(floor, Vec3::new(0.0, -0.5, 0.0), Vec3::new(40.0, 1.0, 40.0));
        Some(s)
    }

    fn add_box(&mut self, material: MaterialId, center: Vec3, size: Vec3) {
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        self.r.scene_mut().spawn(desc).expect("instance");
    }

    /// A thin 1 m panel one metre up, over the origin: its shadow falls around `(1, 0, 0)`.
    fn panel(&mut self, material: MaterialId) {
        self.add_box(
            material,
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 0.05, 1.0),
        );
    }

    /// The scene's one masked instance of the standard material: alpha 0.3, cutoff `cutoff`.
    fn masked(&mut self, name: &str, cutoff: f32) -> MaterialId {
        let mut rt = self.runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Masked))
            .unwrap();
        let data = PbrMaterialData {
            name: name.into(),
            base_color: [0.8, 0.8, 0.8, 0.3],
            alpha_mode: PbrAlphaMode::Mask(cutoff),
            double_sided: true,
            ..PbrMaterialData::default()
        };
        rt.add_instance(self.r.scene_mut(), data.to_instance().unwrap())
            .unwrap()
    }

    /// Lit luminance of the floor at `(1, 0, 0)`, seen from straight above it.
    fn shadowed_floor(&mut self) -> f32 {
        self.runtime.lock().unwrap().wait_idle(WAIT);
        let view = View::perspective(ViewId(0), at(1.0, 5.0, 1.0), 0.5, SIZE, SIZE)
            .looking_at(at(1.0, 0.0, 0.0));
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
        }
        let hdr = self
            .lighting
            .read_capture(self.r.device(), view.id, LIT_HDR)
            .expect("capture")
            .to_f32()
            .expect("float texels");
        let c = (SIZE / 2 * SIZE + SIZE / 2) as usize;
        luminance([hdr[c][0], hdr[c][1], hdr[c][2]])
    }
}

#[test]
fn masked_surfaces_cast_cut_out_shadows() {
    let Some(mut open) = Scene::new() else {
        return;
    };
    let unshadowed = open.shadowed_floor();

    let mut solid = Scene::new().unwrap();
    let opaque = solid.r.scene_mut().add_material(MaterialParams::default());
    solid.panel(opaque);
    let opaque_shadow = solid.shadowed_floor();

    let mut cut = Scene::new().unwrap();
    let id = cut.masked("leaf", 0.5);
    cut.panel(id);
    let cut_shadow = cut.shadowed_floor();
    // The same panel with its mask above the cutoff casts a full shadow again.
    cut.runtime
        .lock()
        .unwrap()
        .set_parameter("leaf", ALPHA_CUTOFF, ParameterValue::Float(0.2))
        .unwrap();
    let kept_shadow = cut.shadowed_floor();
    eprintln!(
        "floor at (1, 0, 0): {unshadowed} open, {opaque_shadow} under an opaque panel, \
         {cut_shadow} under a cut-out panel, {kept_shadow} under a kept masked panel"
    );
    assert!(
        opaque_shadow < unshadowed * 0.5,
        "the opaque panel casts a shadow: {opaque_shadow} of {unshadowed}"
    );
    assert!(
        cut_shadow > unshadowed * 0.95,
        "alpha 0.3 under cutoff 0.5 casts no shadow: {cut_shadow} of {unshadowed}"
    );
    assert!(
        kept_shadow < unshadowed * 0.5,
        "alpha 0.3 over cutoff 0.2 casts a shadow: {kept_shadow} of {unshadowed}"
    );
}
